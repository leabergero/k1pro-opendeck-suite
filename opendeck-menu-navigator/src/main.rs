use openaction::*;
use serde::Serialize;
use std::path::PathBuf;
use std::process::exit;

#[cfg(not(target_os = "windows"))]
use tokio::signal::unix::{SignalKind, signal};

/// Ruta del índice de profiles de OpenDeck para un device: guarda qué profile está
/// activo ahora mismo (`{"selected_profile": "..."}`). Solo Linux por ahora (mismo
/// alcance que el resto del proyecto).
fn profiles_index_path(device_id: &str) -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home)
        .join(".config/opendeck/profiles")
        .join(format!("{device_id}.json"))
}

/// Carpeta con un archivo .json por cada Profile creado para ese device. El nombre del
/// archivo (sin extensión) ES el nombre del Profile tal cual lo ve el usuario en OpenDeck.
fn profiles_dir_path(device_id: &str) -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home)
        .join(".config/opendeck/profiles")
        .join(device_id)
}

/// Lee qué Profile está activo ahora mismo para este device, según el archivo que
/// persiste el daemon de OpenDeck.
fn read_current_profile(device_id: &str) -> Option<String> {
    let content = std::fs::read_to_string(profiles_index_path(device_id)).ok()?;
    let v: serde_json::Value = serde_json::from_str(&content).ok()?;
    v.get("selected_profile")?.as_str().map(|s| s.to_string())
}

/// Último Profile que el plugin mismo fijó por device, actualizado de forma optimista
/// en `switch_profile` (antes de que el daemon, un proceso externo, termine de
/// persistirlo en disco vía `--process-message`).
static CURRENT_PROFILE: std::sync::LazyLock<tokio::sync::Mutex<std::collections::HashMap<String, String>>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(std::collections::HashMap::new()));

/// Profile que el plugin considera activo AHORA para este device. Prioriza el último
/// valor que el propio plugin fijó por sobre releer el archivo de OpenDeck: girar los
/// knobs en sucesión rápida dispara varios `dial_rotate` antes de que el daemon
/// (proceso separado) alcance a escribir el nuevo `selected_profile` en disco, y leerlo
/// en ese momento devolvía un valor desactualizado — eso era lo que hacía que knob2
/// "saltara" al grupo de knob1 a veces. Solo cae al archivo en disco la primera vez
/// (recién arrancado el plugin, sin ningún cambio propio todavía, o si el usuario
/// cambió de Profile manualmente desde la UI de OpenDeck en vez de usar los knobs).
async fn current_profile(device_id: &str) -> Option<String> {
    if let Some(p) = CURRENT_PROFILE.lock().await.get(device_id) {
        return Some(p.clone());
    }
    read_current_profile(device_id)
}

/// Lista todos los Profiles existentes para este device, ordenados alfabéticamente.
/// Esto es lo que hace que el ciclo sea dinámico: crear o borrar un Profile en la UI
/// normal de OpenDeck lo agrega/quita automáticamente, sin tocar ninguna configuración.
fn list_profiles(device_id: &str) -> Vec<String> {
    let dir = profiles_dir_path(device_id);
    let mut names = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().map(|e| e == "json").unwrap_or(false) {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    names.push(stem.to_string());
                }
            }
        }
    }
    names.sort();
    names
}

/// Crea el archivo de un Profile nuevo, vacío (6 teclas sin acción, sin knobs
/// configurados) — exactamente la misma estructura mínima que usa OpenDeck para un
/// Profile recién creado desde su UI. Devuelve `Ok(true)` si lo creó, `Ok(false)` si ya
/// existía (no lo sobrescribe, para no perder configuración).
fn create_profile_file(device_id: &str, name: &str) -> Result<bool, String> {
    let dir = profiles_dir_path(device_id);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

    let path = dir.join(format!("{name}.json"));
    if path.exists() {
        return Ok(false);
    }

    let empty = serde_json::json!({
        "keys": [null, null, null, null, null, null],
        "sliders": []
    });
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&empty).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;

    Ok(true)
}

/// El "grupo" (menú principal) de un Profile es la parte antes de " - ". Un Profile sin
/// " - " en el nombre es su propio grupo de un solo elemento (sin submenús).
/// Ej: "Excel - Fórmulas" y "Excel - Formato" comparten el grupo "Excel".
fn group_of(profile: &str) -> &str {
    profile.split(" - ").next().unwrap_or(profile).trim()
}

/// Módulo matemático (siempre da [0, len)), a diferencia de `%` en Rust con negativos.
/// Lo necesita el giro hacia atrás (step negativo).
fn wrap_idx(idx: i64, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let len = len as i64;
    (((idx % len) + len) % len) as usize
}

#[derive(Serialize)]
struct SwitchProfileEvent<'a> {
    event: &'static str,
    device: &'a str,
    profile: &'a str,
}

/// Contexts de slider (knob) fijos para este device: 0=knob1 (menú), 1=knob2
/// (submenú), 2=knob3 (volumen). Los tres se sincronizan siempre desde el Profile
/// "Default", para que el volumen no quede pisado por accidente al editar un
/// Profile individual y siempre responda igual sin importar el menú/submenú activo.
const SYNCED_KNOB_CONTEXTS: [&str; 3] = ["Encoder.0.0", "Encoder.1.0", "Encoder.2.0"];

/// Sobrescribe los sliders de `target_profile` en disco para que knob1/knob2/knob3
/// sean una copia exacta de los que tiene el Profile "Default" EN ESTE MOMENTO — así
/// nunca se desincronizan ni hace falta volver a asignarlos a mano en cada Profile
/// nuevo: basta con configurarlos una vez en Default y de ahí se propagan solos en
/// cada cambio de menú/submenú. Todo `keys` del target no se toca.
fn sync_menu_knobs(device_id: &str, target_profile: &str) {
    if target_profile == "Default" {
        return;
    }

    let is_menu_knob = |s: &serde_json::Value| {
        matches!(
            s.get("context").and_then(|c| c.as_str()),
            Some(ctx) if SYNCED_KNOB_CONTEXTS.contains(&ctx)
        )
    };

    let default_path = profiles_dir_path(device_id).join("Default.json");
    let Some(default_json) = std::fs::read_to_string(&default_path)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
    else {
        return;
    };
    let synced: Vec<serde_json::Value> = default_json
        .get("sliders")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter(|s| is_menu_knob(s)).cloned().collect())
        .unwrap_or_default();
    if synced.is_empty() {
        return;
    }

    let target_path = profiles_dir_path(device_id).join(format!("{target_profile}.json"));
    let Some(mut target_json) = std::fs::read_to_string(&target_path)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
    else {
        return;
    };

    let mut sliders: Vec<serde_json::Value> = target_json
        .get("sliders")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    sliders.retain(|s| !is_menu_knob(s));
    sliders.extend(synced);
    target_json["sliders"] = serde_json::Value::Array(sliders);

    if let Ok(pretty) = serde_json::to_string_pretty(&target_json) {
        if let Err(e) = std::fs::write(&target_path, pretty) {
            log::warn!("No pude sincronizar knob1/knob2 en '{target_profile}': {e}");
        }
    }
}

/// Le pide a OpenDeck que cambie de Profile. El evento de protocolo "switchProfile"
/// (vía WebSocket, lo que usa el SDK `openaction`) tiene una whitelist hardcodeada en
/// el daemon (`src-tauri/src/events/inbound/mod.rs` de nekename/OpenDeck) que solo
/// permite los UUIDs "com.amansprojects.starterpack.sdPlugin" y
/// "opendeck_alternative_elgato_implementation" — cualquier otro plugin (como este) es
/// descartado en silencio, sin loguear nada. Por eso se usa en cambio el flag CLI
/// `--process-message`: como OpenDeck es una app Tauri de instancia única, lanzar
/// `opendeck --process-message '<json>'` reenvía esos argv al proceso ya corriendo,
/// que los procesa con `skip_auth=true` (mismo código que usan los deep links
/// `streamdeck://`), saltándose esa whitelist por completo.
async fn switch_profile(device_id: &str, profile: String) {
    CURRENT_PROFILE
        .lock()
        .await
        .insert(device_id.to_string(), profile.clone());
    sync_menu_knobs(device_id, &profile);
    log::info!("Cambiando a profile '{profile}' en device {device_id}");
    let ev = SwitchProfileEvent {
        event: "switchProfile",
        device: device_id,
        profile: &profile,
    };
    let Ok(json) = serde_json::to_string(&ev) else {
        return;
    };
    if !forward_via_dbus(&json).await {
        // Fallback: si DBus no está (otra sesión, gdbus ausente), el binario sigue
        // funcionando aunque tarde. Peor lento que sin cambiar de Profile.
        if let Err(e) = tokio::process::Command::new("opendeck")
            .arg("--process-message")
            .arg(&json)
            .status()
            .await
        {
            log::warn!("switchProfile (--process-message) falló: {e}");
        }
    }
}

/// El reenvío de `--process-message` funciona porque OpenDeck es una app Tauri de
/// instancia única, pero pagarlo lanzando el binario cuesta carísimo: arranca GTK/WebKit
/// entero solo para pasar el mensaje y recién ahí sale. Medido en este equipo: **4,2-4,6 s
/// por cada cambio de Profile**, que era todo el retardo que se sentía al girar el knob.
///
/// El plugin single-instance de Tauri v2 expone ese MISMO reenvío en el bus de sesión
/// (`ExecuteCallback(argv, cwd)`), así que se le manda el argv directo al proceso que ya
/// está corriendo, sin arrancar nada: **25 ms medidos**, mismo efecto exacto. Se usa
/// `gdbus` (glib, ya instalado) en vez de sumar una dependencia de DBus al plugin.
async fn forward_via_dbus(json: &str) -> bool {
    // GVariant escapa las strings igual que JSON, así que serializar el JSON como string
    // JSON da un literal GVariant válido — es lo que mete las comillas internas escapadas.
    let Ok(quoted) = serde_json::to_string(json) else {
        return false;
    };
    let argv = format!("[\"opendeck\", \"--process-message\", {quoted}]");

    match tokio::process::Command::new("/usr/bin/gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "me.amankhanna.opendeck.SingleInstance",
            "--object-path",
            "/me/amankhanna/opendeck/SingleInstance",
            "--method",
            "org.SingleInstance.DBus.ExecuteCallback",
            &argv,
            "/",
        ])
        .stdout(std::process::Stdio::null())
        .status()
        .await
    {
        Ok(s) if s.success() => true,
        other => {
            log::warn!("switchProfile por DBus falló ({other:?}), caigo al binario");
            false
        }
    }
}

/// Estado de un gesto de giro en curso para un knob de navegación: cuánto se
/// acumuló hasta ahora y un número de generación que identifica a este gesto.
struct RotateState {
    accumulated: i64,
    generation: u64,
}

/// Gesto de giro en curso por knob de navegación (menú/submenú), por `context` —
/// `context` es único por instancia de acción, así que distingue knob1 de knob2 sin
/// ambigüedad.
static ROTATE_STATE: std::sync::LazyLock<tokio::sync::Mutex<std::collections::HashMap<String, RotateState>>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(std::collections::HashMap::new()));

/// Período de silencio que debe pasar, sin ningún tick nuevo del mismo knob, antes de
/// ejecutar la navegación. El encoder físico genera un evento `dial_rotate` por cada
/// detent que pasa, así que un solo gesto de giro (incluso media vuelta) dispara
/// muchos ticks seguidos; sin esto cada uno saltaría un menú, y "media vuelta" saltaba
/// 5, 6 o más de una sola pasada en vez de avanzar 1 sola posición. No aplica a knob3
/// (volumen), que sí debe responder a cada tick de inmediato.
const ROTATE_QUIET_PERIOD: std::time::Duration = std::time::Duration::from_millis(250);

/// Acumula `step` en el gesto de giro en curso para este knob y (re)programa su
/// resolución: si no llega ningún tick nuevo de este mismo knob durante
/// `ROTATE_QUIET_PERIOD`, ejecuta `navigate_group`/`navigate_submenu` con UN solo paso
/// (el signo de todo lo acumulado durante el gesto), sin importar cuántos detents
/// pasaron. Si llega un tick nuevo antes de que se cumpla el período de silencio, este
/// `generation` queda obsoleto y la tarea pendiente no hace nada al despertar — el
/// tick nuevo ya programó la suya.
async fn debounce_rotate(context: String, device: String, action: &'static str, step: i64) {
    let generation = {
        let mut state = ROTATE_STATE.lock().await;
        let entry = state.entry(context.clone()).or_insert(RotateState {
            accumulated: 0,
            generation: 0,
        });
        entry.accumulated += step;
        entry.generation = entry.generation.wrapping_add(1);
        entry.generation
    };

    tokio::spawn(async move {
        tokio::time::sleep(ROTATE_QUIET_PERIOD).await;
        let total = {
            let mut state = ROTATE_STATE.lock().await;
            match state.get(&context) {
                Some(entry) if entry.generation == generation => {
                    let total = entry.accumulated;
                    state.remove(&context);
                    Some(total)
                }
                _ => None,
            }
        };
        let Some(total) = total else { return };
        let step = total.signum();
        if step == 0 {
            return;
        }
        match action {
            "menu" => navigate_group(&device, step).await,
            "submenu" => navigate_submenu(&device, step).await,
            _ => {}
        }
    });
}

/// knob1: avanza/retrocede `step` posiciones entre los GRUPOS (menús principales)
/// existentes, aterrizando siempre en el primer Profile (alfabético) de ese grupo.
async fn navigate_group(device_id: &str, step: i64) {
    let profiles = list_profiles(device_id);
    if profiles.is_empty() {
        log::warn!("No hay profiles creados para el device {device_id}");
        return;
    }

    let current = current_profile(device_id)
        .await
        .unwrap_or_else(|| profiles[0].clone());
    let current_group = group_of(&current).to_string();

    let mut groups: Vec<String> = Vec::new();
    for p in &profiles {
        let g = group_of(p).to_string();
        if !groups.contains(&g) {
            groups.push(g);
        }
    }

    let idx = groups
        .iter()
        .position(|g| g == &current_group)
        .unwrap_or(0);
    let new_idx = wrap_idx(idx as i64 + step, groups.len());
    let new_group = &groups[new_idx];

    if let Some(target) = profiles.iter().find(|p| group_of(p) == new_group) {
        switch_profile(device_id, target.clone()).await;
    }
}

/// knob2: avanza/retrocede `step` posiciones DENTRO de los Profiles que comparten el
/// grupo del Profile actualmente activo. Si el grupo tiene un solo Profile (sin
/// submenús), no hace nada.
async fn navigate_submenu(device_id: &str, step: i64) {
    let profiles = list_profiles(device_id);
    if profiles.is_empty() {
        return;
    }

    let current = current_profile(device_id)
        .await
        .unwrap_or_else(|| profiles[0].clone());
    let current_group = group_of(&current).to_string();

    let siblings: Vec<&String> = profiles
        .iter()
        .filter(|p| group_of(p) == current_group)
        .collect();
    if siblings.len() <= 1 {
        return;
    }

    let idx = siblings.iter().position(|p| **p == current).unwrap_or(0);
    let new_idx = wrap_idx(idx as i64 + step, siblings.len());
    switch_profile(device_id, siblings[new_idx].clone()).await;
}

/// Pulsación de knob1: en vez de avanzar, vuelve siempre al Profile "Default" (si existe).
async fn go_to_default(device_id: &str) {
    let profiles = list_profiles(device_id);
    if profiles.iter().any(|p| p == "Default") {
        switch_profile(device_id, "Default".to_string()).await;
    } else {
        log::warn!("No existe un Profile 'Default' para el device {device_id}");
    }
}

/// Estado de conteo de toques en curso para la pulsación de knob2: cuántas pulsaciones
/// van en esta ráfaga y un número de generación para descartar resoluciones obsoletas
/// (mismo patrón que `RotateState`/`ROTATE_STATE`, pero para el push en vez del giro).
struct TapState {
    count: u32,
    generation: u64,
}

static TAP_STATE: std::sync::LazyLock<tokio::sync::Mutex<std::collections::HashMap<String, TapState>>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(std::collections::HashMap::new()));

/// Período de silencio para agrupar pulsaciones sucesivas de knob2 en 1/2/3+ toques,
/// análogo a `ROTATE_QUIET_PERIOD` pero para el push: nada se ejecuta hasta que pasa
/// este tiempo sin una pulsación nueva, así un toque de más siempre tiene tiempo de
/// "engancharse" a la ráfaga en vez de disparar la acción de 1 toque antes de tiempo.
/// 600ms (más largo que los ~450ms de un doble click de mouse) porque el push de un
/// knob físico es más lento de repetir que un click.
const TAP_QUIET_PERIOD: std::time::Duration = std::time::Duration::from_millis(600);

const DEFAULT_TAP2_ACTION: &str = "monitors_off";
const DEFAULT_TAP3_ACTION: &str = "shutdown";

/// Cuenta pulsaciones de knob2 (acción "submenu") y, tras `TAP_QUIET_PERIOD` sin una
/// nueva, resuelve la ráfaga completa:
/// - 1 toque  -> función ORIGINAL de knob2 (ir al primer submenú del grupo activo)
/// - 2 toques -> acción elegida en el PI para "tap2Action" (default: apagar monitores)
/// - 3+ toques -> acción elegida en el PI para "tap3Action" (default: apagar la PC)
async fn handle_submenu_press(context: String, device: String, settings: serde_json::Value) {
    let generation = {
        let mut state = TAP_STATE.lock().await;
        let entry = state.entry(context.clone()).or_insert(TapState { count: 0, generation: 0 });
        entry.count += 1;
        entry.generation = entry.generation.wrapping_add(1);
        entry.generation
    };

    tokio::spawn(async move {
        tokio::time::sleep(TAP_QUIET_PERIOD).await;
        let count = {
            let mut state = TAP_STATE.lock().await;
            match state.get(&context) {
                Some(entry) if entry.generation == generation => {
                    let count = entry.count;
                    state.remove(&context);
                    Some(count)
                }
                _ => None,
            }
        };
        let Some(count) = count else { return };
        match count {
            1 => go_to_group_first(&device).await,
            2 => run_tap_action(setting_str(&settings, "tap2Action", DEFAULT_TAP2_ACTION)).await,
            _ => run_tap_action(setting_str(&settings, "tap3Action", DEFAULT_TAP3_ACTION)).await,
        }
    });
}

fn setting_str<'a>(settings: &'a serde_json::Value, key: &str, default: &'a str) -> &'a str {
    settings.get(key).and_then(|v| v.as_str()).unwrap_or(default)
}

/// Ejecuta la función elegida en el desplegable del property inspector para 2 o 3+
/// toques de knob2. Todas se lanzan en background y no bloquean el manejo del evento.
async fn run_tap_action(name: &str) {
    log::info!("knob2: ejecutando acción de toque '{name}'");
    let result = match name {
        "monitors_off" => set_monitors_power(false).await,
        "lock" => tokio::process::Command::new("xdg-screensaver").arg("lock").status().await.map(|_| ()),
        "suspend" => tokio::process::Command::new("systemctl").arg("suspend").status().await.map(|_| ()),
        "reboot" => tokio::process::Command::new("systemctl").arg("reboot").status().await.map(|_| ()),
        "shutdown" => tokio::process::Command::new("systemctl").arg("poweroff").status().await.map(|_| ()),
        _ => Ok(()), // "none" o valor desconocido: no hacer nada
    };
    if let Err(e) = result {
        log::warn!("knob2: la acción de toque '{name}' falló: {e}");
    }
}

/// Apaga los monitores sin tocar la sesión de GNOME: en Wayland/Mutter el método directo
/// es la propiedad DBus `PowerSaveMode` de `org.gnome.Mutter.DisplayConfig` (3=off, 0=on).
/// La sesión sigue corriendo entera. Reemplaza al alias `apagar` de .bashrc
/// (`xdg-screensaver lock`, que bloquea la sesión pero no corta la pantalla de
/// inmediato) — ese sigue disponible en el desplegable como opción "lock".
///
/// Mutter debería reencenderlos solo con cualquier mouse/tecla real, pero medido en este
/// equipo esa vuelta automática tarda notoriamente (varios segundos) — no depende de
/// nuestro código, es el propio manejo de idle-wake de Mutter. Por eso además se llama a
/// `set_monitors_power(true)` al toque desde CUALQUIER interacción con los knobs del K1
/// Pro (`wake_on_input`, abajo): un giro o push cualquiera los reenciende al instante sin
/// esperar a que el mouse/teclado lo note.
async fn set_monitors_power(on: bool) -> std::io::Result<()> {
    let value = if on { "0" } else { "3" };
    tokio::process::Command::new("gdbus")
        .args([
            "call", "--session",
            "--dest", "org.gnome.Mutter.DisplayConfig",
            "--object-path", "/org/gnome/Mutter/DisplayConfig",
            "--method", "org.freedesktop.DBus.Properties.Set",
            "org.gnome.Mutter.DisplayConfig", "PowerSaveMode", &format!("<int32 {value}>"),
        ])
        .status()
        .await
        .map(|_| ())
}

/// Reenciende los monitores en background sin esperar el resultado. Se llama al inicio
/// de todo `dial_down`/`dial_rotate` de los 3 knobs: si estaban apagados, cualquier toque
/// o giro del K1 Pro los despierta al instante, sin depender de que Mutter note un
/// mouse/teclado real (lo que tarda bastante más). Si ya estaban encendidos, el llamado
/// es inofensivo (poner PowerSaveMode en 0 cuando ya está en 0 no hace nada visible).
fn wake_monitors() {
    tokio::spawn(async {
        if let Err(e) = set_monitors_power(true).await {
            log::warn!("No pude reencender los monitores: {e}");
        }
    });
}

/// Pulsación de knob2: en vez de avanzar, vuelve siempre al primer submenú (alfabético)
/// del grupo activo en este momento.
async fn go_to_group_first(device_id: &str) {
    let profiles = list_profiles(device_id);
    if profiles.is_empty() {
        return;
    }
    let current = current_profile(device_id)
        .await
        .unwrap_or_else(|| profiles[0].clone());
    let current_group = group_of(&current).to_string();
    if let Some(first) = profiles.iter().find(|p| group_of(p) == current_group) {
        switch_profile(device_id, first.clone()).await;
    }
}

/// knob3: sube/baja el volumen general `step.abs() * 2`% (vía PipeWire/wpctl, ya
/// presente en el sistema — no depende de pactl/PulseAudio).
async fn adjust_volume(step: i64) {
    let pct = step.unsigned_abs() * 2;
    let arg = if step > 0 {
        format!("{pct}%+")
    } else {
        format!("{pct}%-")
    };
    run_wpctl(["set-volume", "@DEFAULT_AUDIO_SINK@", &arg]).await;
}

/// Pulsación de knob3: mutea/desmutea el audio.
async fn toggle_mute() {
    run_wpctl(["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"]).await;
}

/// Corre `wpctl` y loguea stdout/stderr/exit code en cualquier resultado que no sea
/// éxito silencioso, para poder diagnosticar fallas de entorno (XDG_RUNTIME_DIR,
/// PATH, etc.) sin tener que reproducir el bug a mano.
async fn run_wpctl<const N: usize>(args: [&str; N]) {
    match tokio::process::Command::new("wpctl").args(args).output().await {
        Ok(out) if out.status.success() => {
            log::info!("wpctl {args:?} OK: {}", String::from_utf8_lossy(&out.stdout).trim());
        }
        Ok(out) => {
            log::warn!(
                "wpctl {args:?} salió con {}: stdout={:?} stderr={:?}",
                out.status,
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        }
        Err(e) => {
            log::warn!("wpctl {args:?} no se pudo ejecutar: {e}");
        }
    }
}

struct GlobalEventHandler {}
impl openaction::GlobalEventHandler for GlobalEventHandler {}

struct ActionEventHandler {}
impl openaction::ActionEventHandler for ActionEventHandler {
    /// Pulsar el knob: knob1 y knob3 actúan directo; knob2 (submenu) pasa por el conteo
    /// de toques (`handle_submenu_press`) para distinguir 1/2/3+ pulsaciones.
    async fn dial_down(
        &self,
        event: DialPressEvent,
        _outbound: &mut OutboundEventManager,
    ) -> EventHandlerResult {
        log::info!("dial_down recibido: action={} device={}", event.action, event.device);
        wake_monitors();
        let action = event.action.rsplit('.').next().unwrap_or("");
        match action {
            "menu" => go_to_default(&event.device).await,
            "submenu" => {
                handle_submenu_press(event.context.clone(), event.device.clone(), event.payload.settings.clone())
                    .await
            }
            "volume" => toggle_mute().await,
            _ => {}
        }
        Ok(())
    }

    /// Girar el knob: avanza (derecha) o retrocede (izquierda) según el signo de ticks.
    /// knob1/knob2 pasan por `debounce_rotate`, que junta todo el gesto de giro (por
    /// ejemplo media vuelta entera) en 1 solo paso de menú en vez de uno por detent.
    /// knob3 (volumen) no se debounce: cada tick debe sumar/restar de inmediato para
    /// que girarlo rápido suba/baje el volumen rápido, como se espera.
    async fn dial_rotate(
        &self,
        event: DialRotateEvent,
        _outbound: &mut OutboundEventManager,
    ) -> EventHandlerResult {
        log::info!(
            "dial_rotate recibido: action={} device={} ticks={}",
            event.action,
            event.device,
            event.payload.ticks
        );
        wake_monitors();
        let action = event.action.rsplit('.').next().unwrap_or("");
        let step = event.payload.ticks as i64;
        if step == 0 {
            return Ok(());
        }
        match action {
            "menu" => debounce_rotate(event.context.clone(), event.device.clone(), "menu", step).await,
            "submenu" => {
                debounce_rotate(event.context.clone(), event.device.clone(), "submenu", step).await
            }
            "volume" => adjust_volume(step).await,
            _ => {}
        }
        Ok(())
    }

    /// Al abrir el property inspector: manda diagnóstico (profile actual, y la lista de
    /// grupos o de submenús según cuál acción sea) para que el usuario vea qué detecta
    /// el plugin en este momento, sin tener que adivinar.
    async fn property_inspector_did_appear(
        &self,
        event: PropertyInspectorAppearEvent,
        outbound: &mut OutboundEventManager,
    ) -> EventHandlerResult {
        let action = event.action.rsplit('.').next().unwrap_or("");
        let profiles = list_profiles(&event.device);
        let current = current_profile(&event.device).await.unwrap_or_default();
        let current_group = group_of(&current).to_string();

        let list: Vec<String> = match action {
            "menu" => {
                let mut groups = Vec::new();
                for p in &profiles {
                    let g = group_of(p).to_string();
                    if !groups.contains(&g) {
                        groups.push(g);
                    }
                }
                groups
            }
            "submenu" => profiles
                .iter()
                .filter(|p| group_of(p) == current_group)
                .cloned()
                .collect(),
            _ => vec![],
        };

        let payload = serde_json::json!({
            "event": "diagnostics",
            "currentProfile": current,
            "currentGroup": current_group,
            "list": list,
        });
        let _ = outbound
            .send_to_property_inspector(event.context, payload)
            .await;
        Ok(())
    }

    /// El property inspector llamó a setSettings. Si trae `createRequest` (el usuario
    /// tipeó un nombre y tocó "Crear"), crea el archivo del Profile nuevo (si no existe
    /// ya) y cambia a él de inmediato, para que el usuario empiece a configurar sus
    /// teclas ahí mismo sin tener que ir a la UI de OpenDeck.
    async fn did_receive_settings(
        &self,
        event: DidReceiveSettingsEvent,
        outbound: &mut OutboundEventManager,
    ) -> EventHandlerResult {
        let Some(typed_name) = event
            .payload
            .settings
            .get("createRequest")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        else {
            return Ok(());
        };

        // Consumir el pedido de inmediato: si no limpiamos createRequest de los settings
        // persistentes de esta acción, OpenDeck lo vuelve a mandar en cada carga del
        // Profile/plugin y reintentaríamos crear/cambiar de nuevo indefinidamente.
        let _ = outbound
            .set_settings(event.context.clone(), serde_json::json!({}))
            .await;

        // Si se crea desde el PI del knob2 (submenu) y el usuario tipeó solo el nombre
        // del submenú sin el prefijo "Grupo - ", se lo anteponemos nosotros con el
        // grupo activo en este momento. Sin esto, un nombre sin guion queda como su
        // propio grupo de un solo elemento, y aparece en el ciclo de knob1 en vez de
        // anidado dentro del grupo donde el usuario quería que esté.
        let action = event.action.rsplit('.').next().unwrap_or("");
        let name = if action == "submenu" && !typed_name.contains(" - ") {
            let current = current_profile(&event.device).await.unwrap_or_default();
            let group = group_of(&current);
            if group.is_empty() {
                typed_name
            } else {
                format!("{group} - {typed_name}")
            }
        } else {
            typed_name
        };

        match create_profile_file(&event.device, &name) {
            Ok(true) => log::info!("Profile '{name}' creado para device {}", event.device),
            Ok(false) => log::info!("Profile '{name}' ya existía, cambiando igual"),
            Err(e) => {
                log::warn!("No pude crear el profile '{name}': {e}");
                return Ok(());
            }
        }
        switch_profile(&event.device, name).await;
        Ok(())
    }
}

async fn connect() {
    if let Err(error) = init_plugin(GlobalEventHandler {}, ActionEventHandler {}).await {
        log::error!("Failed to initialize plugin: {}", error);
        exit(1);
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
async fn sigterm() -> Result<(), Box<dyn std::error::Error>> {
    let mut sig = signal(SignalKind::terminate())?;
    sig.recv().await;
    Ok(())
}

#[cfg(target_os = "windows")]
async fn sigterm() -> Result<(), Box<dyn std::error::Error>> {
    std::future::pending::<()>().await;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    simplelog::TermLogger::init(
        simplelog::LevelFilter::Info,
        simplelog::Config::default(),
        simplelog::TerminalMode::Stdout,
        simplelog::ColorChoice::Never,
    )
    .unwrap();

    tokio::select! {
        _ = connect() => {},
        _ = sigterm() => {},
    }

    log::info!("Shutting down");
    Ok(())
}
