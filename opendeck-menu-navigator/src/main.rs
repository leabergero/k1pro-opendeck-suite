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
/// (submenú). El knob3 ("Encoder.2.0") queda deliberadamente afuera para que cada
/// Profile pueda tener su propia acción ahí (volumen en uno, brillo en otro, etc.).
const MENU_KNOB_CONTEXTS: [&str; 2] = ["Encoder.0.0", "Encoder.1.0"];

/// Sobrescribe los sliders de `target_profile` en disco para que knob1/knob2 sean una
/// copia exacta de los que tiene el Profile "Default" EN ESTE MOMENTO — así nunca se
/// desincronizan ni hace falta volver a asignarlos a mano en cada Profile nuevo: basta
/// con configurarlos una vez en Default y de ahí se propagan solos en cada cambio de
/// menú/submenú. El resto de `sliders` (knob3) y todo `keys` del target no se toca.
fn sync_menu_knobs(device_id: &str, target_profile: &str) {
    if target_profile == "Default" {
        return;
    }

    let is_menu_knob = |s: &serde_json::Value| {
        matches!(
            s.get("context").and_then(|c| c.as_str()),
            Some(ctx) if MENU_KNOB_CONTEXTS.contains(&ctx)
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
    if let Err(e) = tokio::process::Command::new("opendeck")
        .arg("--process-message")
        .arg(json)
        .status()
        .await
    {
        log::warn!("switchProfile (--process-message) falló: {e}");
    }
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
    /// Pulsar el knob: mismo efecto que girarlo un paso hacia adelante.
    async fn dial_down(
        &self,
        event: DialPressEvent,
        _outbound: &mut OutboundEventManager,
    ) -> EventHandlerResult {
        log::info!("dial_down recibido: action={} device={}", event.action, event.device);
        let action = event.action.rsplit('.').next().unwrap_or("");
        match action {
            "menu" => go_to_default(&event.device).await,
            "submenu" => go_to_group_first(&event.device).await,
            "volume" => toggle_mute().await,
            _ => {}
        }
        Ok(())
    }

    /// Girar el knob: avanza (derecha) o retrocede (izquierda) según el signo de ticks.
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
        let action = event.action.rsplit('.').next().unwrap_or("");
        let step = event.payload.ticks as i64;
        if step == 0 {
            return Ok(());
        }
        match action {
            "menu" => navigate_group(&event.device, step).await,
            "submenu" => navigate_submenu(&event.device, step).await,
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
