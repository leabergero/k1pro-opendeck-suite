use device::{handle_error, handle_set_image_no_flush};
use mirajazz::device::Device;
use openaction::*;
use std::time::Duration;
use std::{collections::HashMap, process::exit, sync::LazyLock};
use tokio::sync::{Mutex, RwLock};
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use watcher::watcher_task;

#[cfg(not(target_os = "windows"))]
use tokio::signal::unix::{SignalKind, signal};

mod device;
mod inputs;
mod mappings;
mod watcher;

pub static DEVICES: LazyLock<RwLock<HashMap<String, Device>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));
pub static TOKENS: LazyLock<RwLock<HashMap<String, CancellationToken>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));
/// Modo por device: true = STANDALONE (menús nativos del teclado), false = SOFTWARE (OpenDeck).
/// Lo usan keepalive_task (para no mandar CONNECT en standalone) y device_events_task
/// (para el toggle por gesto de knob y para saltear el dibujado de imágenes en standalone).
pub static STANDALONE: LazyLock<RwLock<HashMap<String, bool>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));
pub static TRACKER: LazyLock<Mutex<TaskTracker>> = LazyLock::new(|| Mutex::new(TaskTracker::new()));
/// Serialización del envío de imágenes. El problema que causaba glitches: OpenDeck manda
/// set_image varias veces para la misma tecla (re-render al arrastrar acciones, etc.), y si
/// cada uno dispara su propio flush (BAT+STP), las imágenes se mandan en ráfaga encimadas y
/// el firmware se desincroniza. Solución "single-flight": un único flush por device puede
/// estar corriendo a la vez; mientras corre, los set_image nuevos solo actualizan el cache y
/// marcan FLUSH_DIRTY. Al terminar, si quedó dirty, se vuelve a mandar (la última versión).
/// Así cada tecla se manda completa, una a la vez, nunca encimada.
pub static FLUSH_RUNNING: LazyLock<RwLock<HashMap<String, bool>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));
pub static FLUSH_DIRTY: LazyLock<RwLock<HashMap<String, bool>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));
/// Marca de tiempo del último set_image encolado por device. El flush espera hasta que
/// pase FLUSH_DEBOUNCE_MS SIN nuevas imágenes (ventana de quietud), así agrupa TODA la
/// ráfaga aunque la codificación tarde. Sin esto, con un encoder lento la ráfaga dura más
/// que el debounce y el flush sale en tandas parciales (se veían solo las últimas teclas).
pub static LAST_QUEUED: LazyLock<RwLock<HashMap<String, std::time::Instant>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));
/// Ventana de quietud, PERO con techo (ver el spawn en `set_image`): el flush sale como
/// máximo a los FLUSH_DEBOUNCE_MS de haber empezado a esperar, aunque sigan llegando
/// imágenes sin pausa. Antes era un debounce "puro" (espera indefinida hasta quietud), y
/// con un GIF animándose OpenDeck manda frames sin parar — nunca hay quietud — así que el
/// plugin se quedaba esperando para siempre y la animación no se veía (quedaba en el
/// último frame estático). Con el techo, cada ventana manda lo último disponible.
const FLUSH_DEBOUNCE_MS: u64 = 40;

/// Índice de ciclo (color/efecto/brillo/velocidad) por "device:acción", para que cada
/// pulsación (o cada "tick" de giro de knob) avance/retroceda al siguiente valor sin
/// necesidad de abrir el property inspector. i64 porque el giro de un knob hacia la
/// izquierda debe poder RETROCEDER el índice (ticks negativos).
pub static CYCLE_IDX: LazyLock<RwLock<HashMap<String, i64>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

/// Módulo "matemático" (siempre da resultado en [0, len)), a diferencia de `%` en Rust que
/// puede devolver negativo. Lo necesita el giro de knob hacia atrás (step negativo).
fn wrap_idx(idx: i64, len: usize) -> usize {
    let len = len as i64;
    (((idx % len) + len) % len) as usize
}

/// 16 colores sólidos predefinidos para el ciclo de "K1 Pro: Color RGB".
const COLOR_PALETTE: [(u8, u8, u8); 16] = [
    (255, 0, 0),     // Rojo
    (255, 80, 0),    // Naranja
    (255, 170, 0),   // Ámbar
    (255, 255, 0),   // Amarillo
    (170, 255, 0),   // Verde lima
    (0, 255, 0),     // Verde
    (0, 255, 140),   // Verde agua
    (0, 255, 255),   // Cian
    (0, 140, 255),   // Celeste
    (0, 0, 255),     // Azul
    (140, 0, 255),   // Violeta
    (255, 0, 255),   // Magenta
    (255, 0, 140),   // Rosa
    (255, 255, 255), // Blanco
    (255, 60, 60),   // Rojo cálido
    (60, 255, 200),  // Mix verde-cian
];

/// Niveles de brillo del ciclo (0-100).
const BRIGHT_LEVELS: [u8; 5] = [20, 40, 60, 80, 100];

/// Cantidad de efectos soportados por el firmware (0=estático … 6=onda).
const EFFECT_COUNT: usize = 7;

/// Niveles de velocidad del ciclo (1=lento … 10=rápido).
const SPEED_LEVELS: [u8; 5] = [1, 3, 5, 7, 10];

struct GlobalEventHandler {}
impl openaction::GlobalEventHandler for GlobalEventHandler {
    async fn plugin_ready(
        &self,
        _outbound: &mut openaction::OutboundEventManager,
    ) -> EventHandlerResult {
        let tracker = TRACKER.lock().await.clone();

        let token = CancellationToken::new();
        tracker.spawn(watcher_task(token.clone()));

        TOKENS
            .write()
            .await
            .insert("_watcher_task".to_string(), token);

        log::info!("Plugin initialized");

        Ok(())
    }

    async fn set_image(
        &self,
        event: SetImageEvent,
        _outbound: &mut OutboundEventManager,
    ) -> EventHandlerResult {
        log::debug!("Asked to set image: {:#?}", event);

        // Skip knobs images
        if event.controller == Some("Encoder".to_string()) {
            log::debug!("Looks like a knob, no need to set image");
            return Ok(());
        }

        // En standalone no escribimos al device (el firmware maneja sus propios menús)
        if STANDALONE.read().await.get(&event.device).copied().unwrap_or(false) {
            log::debug!("Device in standalone, skipping set_image");
            return Ok(());
        }

        let id = event.device.clone();

        if let Some(device) = DEVICES.read().await.get(&event.device) {
            // Acumular la imagen en el cache del device SIN hacer flush todavía.
            handle_set_image_no_flush(device, event)
                .await
                .map_err(async |err| handle_error(&id, err).await)
                .ok();
        } else {
            log::error!("Received event for unknown device: {}", event.device);
            return Ok(());
        }

        // Marcar que hay algo para mandar y registrar el momento (para la ventana de quietud).
        *FLUSH_DIRTY.write().await.entry(id.clone()).or_insert(true) = true;
        LAST_QUEUED
            .write()
            .await
            .insert(id.clone(), std::time::Instant::now());

        // Single-flight: si ya hay un flush corriendo para este device, NO lanzamos otro.
        // El que está corriendo verá el dirty flag al terminar y volverá a mandar la última
        // versión. Así nunca se solapan dos envíos a la vez (causa del glitch por ráfaga).
        {
            let running = FLUSH_RUNNING.read().await;
            if running.get(&id).copied().unwrap_or(false) {
                return Ok(());
            }
        }
        FLUSH_RUNNING.write().await.insert(id.clone(), true);

        let flush_id = id.clone();
        let tracker = TRACKER.lock().await.clone();
        tracker.spawn(async move {
            loop {
                // Ventana de quietud CON TECHO: esperamos hasta que pasen FLUSH_DEBOUNCE_MS
                // desde la última imagen encolada (agrupa ráfagas cortas, ej. cargar un
                // perfil con 6 teclas), pero NUNCA más de FLUSH_DEBOUNCE_MS desde que
                // empezamos a esperar en esta vuelta. Sin el techo, una animación de GIF
                // (que manda frames sin pausa) nunca daba quietud y el flush no salía nunca.
                let wait_start = std::time::Instant::now();
                loop {
                    let elapsed_since_last = LAST_QUEUED
                        .read()
                        .await
                        .get(&flush_id)
                        .map(|t| t.elapsed().as_millis() as u64)
                        .unwrap_or(FLUSH_DEBOUNCE_MS);
                    let elapsed_total = wait_start.elapsed().as_millis() as u64;
                    if elapsed_since_last >= FLUSH_DEBOUNCE_MS || elapsed_total >= FLUSH_DEBOUNCE_MS {
                        break;
                    }
                    let remaining = (FLUSH_DEBOUNCE_MS - elapsed_since_last)
                        .min(FLUSH_DEBOUNCE_MS - elapsed_total)
                        .max(1);
                    tokio::time::sleep(Duration::from_millis(remaining)).await;
                }
                // Tomamos el trabajo: limpiamos dirty antes de mandar.
                *FLUSH_DIRTY.write().await.entry(flush_id.clone()).or_insert(false) = false;

                if !STANDALONE.read().await.get(&flush_id).copied().unwrap_or(false) {
                    if let Some(device) = DEVICES.read().await.get(&flush_id) {
                        if let Err(e) = device.flush().await {
                            handle_error(&flush_id, e).await;
                        }
                    }
                }

                // ¿Llegó algo nuevo mientras mandábamos? Si sí, otra vuelta; si no, terminamos.
                if FLUSH_DIRTY.read().await.get(&flush_id).copied().unwrap_or(false) {
                    continue;
                }
                FLUSH_RUNNING.write().await.insert(flush_id.clone(), false);
                break;
            }
        });

        Ok(())
    }

    async fn set_brightness(
        &self,
        event: SetBrightnessEvent,
        _outbound: &mut OutboundEventManager,
    ) -> EventHandlerResult {
        log::debug!("Asked to set brightness: {:#?}", event);

        // En standalone no tocamos el device
        if STANDALONE.read().await.get(&event.device).copied().unwrap_or(false) {
            return Ok(());
        }

        let id = event.device.clone();

        if let Some(device) = DEVICES.read().await.get(&event.device) {
            device
                .set_brightness(event.brightness)
                .await
                .map_err(async |err| handle_error(&id, err).await)
                .ok();
        } else {
            log::error!("Received event for unknown device: {}", event.device);
        }

        Ok(())
    }
}

/// Parsea "#rrggbb" o "rrggbb" a (r,g,b).
fn parse_hex_rgb(s: &str) -> Option<(u8, u8, u8)> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    Some((
        u8::from_str_radix(&s[0..2], 16).ok()?,
        u8::from_str_radix(&s[2..4], 16).ok()?,
        u8::from_str_radix(&s[4..6], 16).ok()?,
    ))
}

/// Aplica el ciclo de una acción RGB (color/efecto/brillo/velocidad), avanzando `step`
/// posiciones desde el índice actual guardado en CYCLE_IDX (clave "device:acción").
/// `step` = 1 para una pulsación (tecla o knob), o los `ticks` del giro de un knob (puede
/// ser negativo para retroceder). Comparte esta lógica `key_down` y `dial_down`/`dial_rotate`,
/// así que pulsar o girar el knob asignado a una acción RGB tiene el mismo efecto que
/// pulsar la tecla correspondiente.
async fn apply_rgb_cycle(
    action: &str,
    cycle_key: String,
    device: &Device,
    step: i64,
) -> Option<Result<(), mirajazz::error::MirajazzError>> {
    match action {
        "rgbcolor" => {
            let mut map = CYCLE_IDX.write().await;
            let idx = map.entry(cycle_key).or_insert(0);
            let (r, g, b) = COLOR_PALETTE[wrap_idx(*idx, COLOR_PALETTE.len())];
            *idx += step;
            Some(device.set_ring_color(r, g, b).await)
        }
        "rgbeffect" => {
            let mut map = CYCLE_IDX.write().await;
            let idx = map.entry(cycle_key).or_insert(0);
            let effect = wrap_idx(*idx, EFFECT_COUNT) as u8;
            *idx += step;
            Some(device.set_ring_effect(effect).await)
        }
        "rgbbright" => {
            let mut map = CYCLE_IDX.write().await;
            let idx = map.entry(cycle_key).or_insert(0);
            let bright = BRIGHT_LEVELS[wrap_idx(*idx, BRIGHT_LEVELS.len())];
            *idx += step;
            Some(device.set_ring_brightness(bright).await)
        }
        "rgbspeed" => {
            let mut map = CYCLE_IDX.write().await;
            let idx = map.entry(cycle_key).or_insert(0);
            let speed = SPEED_LEVELS[wrap_idx(*idx, SPEED_LEVELS.len())];
            *idx += step;
            Some(device.set_ring_speed(speed).await)
        }
        _ => None,
    }
}

struct ActionEventHandler {}
impl openaction::ActionEventHandler for ActionEventHandler {
    /// Al pulsar una tecla con una acción RGB del K1 Pro, aplica el comando al anillo.
    /// Las acciones leen su config del property inspector (event.payload.settings).
    async fn key_down(
        &self,
        event: KeyEvent,
        _outbound: &mut OutboundEventManager,
    ) -> EventHandlerResult {
        // Solo nos interesan nuestras acciones rgb*.
        let action = event.action.rsplit('.').next().unwrap_or("");
        if !action.starts_with("rgb") {
            return Ok(());
        }

        let devices = DEVICES.read().await;
        // El device del evento, o el único conectado si OpenDeck no lo especifica.
        let device = devices
            .get(&event.device)
            .or_else(|| devices.values().next());
        let Some(device) = device else {
            log::warn!("acción RGB sin device conectado");
            return Ok(());
        };

        // Cada pulsación avanza al siguiente valor del ciclo (no requiere abrir el PI).
        let cycle_key = format!("{}:{}", event.device, action);
        let res = match apply_rgb_cycle(action, cycle_key, device, 1).await {
            Some(r) => r,
            None if action == "rgbbase" => {
                let hex = event.payload.settings.get("color").and_then(|v| v.as_str()).unwrap_or("#0000ff");
                match parse_hex_rgb(hex) {
                    Some((r, g, b)) => device.set_ring_base(r, g, b).await,
                    None => Ok(()),
                }
            }
            None => Ok(()),
        };
        if let Err(e) = res {
            log::warn!("acción RGB {action} falló: {e}");
        }
        Ok(())
    }

    /// Al PULSAR un knob con una acción RGB asignada: mismo efecto que pulsar la tecla
    /// (avanza un paso en el ciclo de color/efecto/brillo/velocidad).
    async fn dial_down(
        &self,
        event: DialPressEvent,
        _outbound: &mut OutboundEventManager,
    ) -> EventHandlerResult {
        let action = event.action.rsplit('.').next().unwrap_or("");
        if !action.starts_with("rgb") {
            return Ok(());
        }

        let devices = DEVICES.read().await;
        let device = devices
            .get(&event.device)
            .or_else(|| devices.values().next());
        let Some(device) = device else {
            log::warn!("acción RGB (dial) sin device conectado");
            return Ok(());
        };

        let cycle_key = format!("{}:{}", event.device, action);
        if let Some(Err(e)) = apply_rgb_cycle(action, cycle_key, device, 1).await {
            log::warn!("acción RGB (dial) {action} falló: {e}");
        }
        Ok(())
    }

    /// Al GIRAR un knob con una acción RGB asignada: avanza/retrocede en el ciclo según el
    /// signo de `ticks` (derecha = siguiente, izquierda = anterior). Permite cambiar color,
    /// efecto, brillo o velocidad directamente girando el knob, sin pulsar nada.
    async fn dial_rotate(
        &self,
        event: DialRotateEvent,
        _outbound: &mut OutboundEventManager,
    ) -> EventHandlerResult {
        let action = event.action.rsplit('.').next().unwrap_or("");
        if !action.starts_with("rgb") || event.payload.ticks == 0 {
            return Ok(());
        }

        let devices = DEVICES.read().await;
        let device = devices
            .get(&event.device)
            .or_else(|| devices.values().next());
        let Some(device) = device else {
            log::warn!("acción RGB (dial) sin device conectado");
            return Ok(());
        };

        let cycle_key = format!("{}:{}", event.device, action);
        let step = event.payload.ticks as i64;
        if let Some(Err(e)) = apply_rgb_cycle(action, cycle_key, device, step).await {
            log::warn!("acción RGB (dial rotate) {action} falló: {e}");
        }
        Ok(())
    }
}

async fn shutdown() {
    let tokens = TOKENS.write().await;

    for (_, token) in tokens.iter() {
        token.cancel();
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
    // Future that would never resolve, so select only acts on OpenDeck connection loss
    // TODO: Proper windows termination handling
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

    shutdown().await;

    let tracker = TRACKER.lock().await.clone();

    log::info!("Waiting for tasks to finish");

    tracker.close();
    tracker.wait().await;

    log::info!("Tasks are finished, exiting now");

    Ok(())
}
