use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use image::{AnimationDecoder, codecs::gif::GifDecoder, codecs::jpeg::JpegEncoder};
use openaction::*;
use std::collections::HashMap;
use std::io::Cursor;
use std::process::exit;
use std::sync::LazyLock;
use std::time::Duration;
use tokio::sync::{Mutex, RwLock};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

#[cfg(not(target_os = "windows"))]
use tokio::signal::unix::{SignalKind, signal};

/// Token de cancelación por contexto de acción (una tecla puede tener un GIF asignado).
/// Permite parar el loop de animación anterior cuando se asigna un GIF nuevo o la tecla
/// desaparece (will_disappear), sin dejar tasks huérfanas corriendo.
static ANIM_TOKENS: LazyLock<RwLock<HashMap<String, CancellationToken>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));
static TRACKER: LazyLock<Mutex<TaskTracker>> = LazyLock::new(|| Mutex::new(TaskTracker::new()));

/// Piso de delay entre frames. Además del caso "GIF declara delay=0" (que los navegadores
/// tratan como ~20ms por convención), este piso mitiga un bug confirmado del CORE de
/// OpenDeck (no nuestro): acciones que llaman `setImage` muy seguido hacen que el proceso
/// `opendeck` entre en un loop de asignación de memoria (memfd_create/mmap/munmap) que
/// nunca se asienta y termina saturando la CPU hasta tildar toda la app — ver
/// https://github.com/nekename/OpenDeck/issues/408 (relacionado:
/// https://github.com/nekename/OpenDeck/issues/249). Confirmado en hardware: con GIFs a su
/// delay nativo (mínimo previo 20ms = hasta 50 fps, y varios GIFs a la vez en un mismo
/// perfil suman aún más `setImage`/seg) el core se tildaba en 1-5 min; con este piso más
/// alto, 9+ min sin señales de cuelgue. No arregla el bug de OpenDeck, solo evita
/// dispararlo — sacar este piso (o bajarlo) si upstream lo corrige.
const MIN_FRAME_DELAY_MS: u64 = 150;

struct DecodedFrame {
    data_url: String,
    delay_ms: u64,
}

/// Decodifica un GIF completo (bytes crudos) a una lista de frames ya codificados como
/// JPEG en data URL, listos para `set_image`. El decoder de GIF de la crate `image` ya
/// entrega cada Frame COMPLETO (no un delta) — el compositing de disposal-method/paleta ya
/// está hecho. Lo único que hacemos acá es aplanar el canal alpha sobre NEGRO: mismo
/// método validado en el driver K1 Pro (sin esto, los GIFs con transparencia muestran un
/// glitch de color, porque el fondo quedaría blanco en vez de negro al descartar el alpha).
fn decode_gif(bytes: &[u8]) -> Result<Vec<DecodedFrame>, String> {
    let decoder = GifDecoder::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let frames = decoder.into_frames();

    let mut out = Vec::new();
    for frame in frames {
        let frame = frame.map_err(|e| e.to_string())?;
        let (numer, denom) = frame.delay().numer_denom_ms();
        let delay_ms = (numer as u64 / (denom as u64).max(1)).max(MIN_FRAME_DELAY_MS);

        let rgba = frame.into_buffer();
        let (w, h) = rgba.dimensions();
        let mut rgb = image::RgbImage::new(w, h);
        for (x, y, p) in rgba.enumerate_pixels() {
            let a = p[3] as f32 / 255.0;
            rgb.put_pixel(
                x,
                y,
                image::Rgb([
                    (p[0] as f32 * a) as u8,
                    (p[1] as f32 * a) as u8,
                    (p[2] as f32 * a) as u8,
                ]),
            );
        }

        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, 90)
            .encode_image(&image::DynamicImage::ImageRgb8(rgb))
            .map_err(|e| e.to_string())?;

        out.push(DecodedFrame {
            data_url: format!("data:image/jpeg;base64,{}", BASE64.encode(&jpeg)),
            delay_ms,
        });
    }

    if out.is_empty() {
        return Err("GIF sin frames".to_string());
    }

    Ok(out)
}

/// Para la animación corriendo (si hay alguna) para este contexto de acción.
async fn stop_animation(context: &str) {
    if let Some(token) = ANIM_TOKENS.write().await.remove(context) {
        token.cancel();
    }
}

/// Arranca (reemplazando cualquier animación previa) el loop para este contexto: manda
/// cada frame con `set_image` y espera su delay nativo, indefinidamente, hasta que se
/// cancele (will_disappear, o un GIF nuevo reemplaza al actual vía did_receive_settings).
async fn start_animation(context: String, gif_b64: String) {
    stop_animation(&context).await;

    let bytes = match BASE64.decode(gif_b64.as_bytes()) {
        Ok(b) => b,
        Err(e) => {
            log::error!("GIF base64 inválido para {context}: {e}");
            return;
        }
    };

    let frames = match decode_gif(&bytes) {
        Ok(f) => f,
        Err(e) => {
            log::error!("No pude decodificar el GIF para {context}: {e}");
            return;
        }
    };

    log::info!("Animación arrancada para {context}: {} frames", frames.len());

    let token = CancellationToken::new();
    ANIM_TOKENS
        .write()
        .await
        .insert(context.clone(), token.clone());

    let tracker = TRACKER.lock().await.clone();
    tracker.spawn(async move {
        loop {
            for frame in &frames {
                if token.is_cancelled() {
                    return;
                }
                if let Some(outbound) = OUTBOUND_EVENT_MANAGER.lock().await.as_mut() {
                    if let Err(e) = outbound
                        .set_image(context.clone(), Some(frame.data_url.clone()), None)
                        .await
                    {
                        log::warn!("set_image falló para {context}: {e}");
                    }
                }
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_millis(frame.delay_ms)) => {},
                    _ = token.cancelled() => return,
                }
            }
        }
    });
}

/// Ejecuta la acción configurada para la pulsación de tecla (independiente de la
/// animación del GIF, que sigue su propio loop): abrir una URL, correr un comando de
/// shell, o simular una combinación de teclas.
async fn run_key_action(action_type: &str, action_value: &str) {
    if action_value.trim().is_empty() {
        return;
    }

    match action_type {
        "url" => {
            if let Err(e) = open::that(action_value) {
                log::warn!("No pude abrir la URL '{action_value}': {e}");
            }
        }
        "command" => {
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            let result = std::process::Command::new("sh")
                .arg("-c")
                .arg(action_value)
                .spawn();
            #[cfg(target_os = "windows")]
            let result = std::process::Command::new("cmd")
                .arg("/C")
                .arg(action_value)
                .spawn();
            if let Err(e) = result {
                log::warn!("No pude ejecutar el comando '{action_value}': {e}");
            }
        }
        // Usa `ydotool key <combo>` (ej. "ctrl+alt+t", "Alt+F4") tal cual lo escribe el
        // usuario — ydotool ya acepta esa sintaxis simbólica directamente, no hace falta
        // mapear nombres a códigos de tecla nosotros. Requiere ydotool instalado y el
        // usuario en el grupo con acceso a /dev/uinput (no requiere ydotoold corriendo).
        // En Wayland (no X11), es la única vía viable: xdotool no funciona ahí.
        "hotkey" => {
            if let Err(e) = std::process::Command::new("ydotool")
                .arg("key")
                .arg(action_value)
                .spawn()
            {
                log::warn!(
                    "No pude simular la combinación '{action_value}' (¿está instalado ydotool?): {e}"
                );
            }
        }
        _ => {}
    }
}

struct GlobalEventHandler {}
impl openaction::GlobalEventHandler for GlobalEventHandler {}

struct ActionEventHandler {}
impl openaction::ActionEventHandler for ActionEventHandler {
    /// Al pulsar la tecla: ejecuta la acción configurada (URL/comando/hotkey), si hay
    /// alguna. La animación del GIF sigue corriendo en su propio loop, sin verse afectada.
    async fn key_down(
        &self,
        event: KeyEvent,
        _outbound: &mut OutboundEventManager,
    ) -> EventHandlerResult {
        let settings = &event.payload.settings;
        let action_type = settings
            .get("actionType")
            .and_then(|v| v.as_str())
            .unwrap_or("none");
        let action_value = settings
            .get("actionValue")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        run_key_action(action_type, action_value).await;
        Ok(())
    }

    /// La tecla aparece (se asigna la acción, se carga el perfil, etc.): si ya tiene un
    /// GIF guardado en settings, arranca la animación.
    async fn will_appear(
        &self,
        event: AppearEvent,
        _outbound: &mut OutboundEventManager,
    ) -> EventHandlerResult {
        if let Some(gif_b64) = event
            .payload
            .settings
            .get("gifData")
            .and_then(|v| v.as_str())
        {
            start_animation(event.context.clone(), gif_b64.to_string()).await;
        }
        Ok(())
    }

    /// La tecla desaparece (se quita la acción, se cambia de perfil): para la animación
    /// para no dejar el loop corriendo en el vacío.
    async fn will_disappear(
        &self,
        event: AppearEvent,
        _outbound: &mut OutboundEventManager,
    ) -> EventHandlerResult {
        stop_animation(&event.context).await;
        Ok(())
    }

    /// El property inspector llamó a setSettings (el usuario eligió un .gif nuevo, o lo
    /// quitó): reemplaza la animación en curso por la nueva, o la detiene si no hay GIF.
    async fn did_receive_settings(
        &self,
        event: DidReceiveSettingsEvent,
        _outbound: &mut OutboundEventManager,
    ) -> EventHandlerResult {
        match event
            .payload
            .settings
            .get("gifData")
            .and_then(|v| v.as_str())
        {
            Some(gif_b64) => start_animation(event.context.clone(), gif_b64.to_string()).await,
            None => stop_animation(&event.context).await,
        }
        Ok(())
    }
}

async fn shutdown() {
    let mut tokens = ANIM_TOKENS.write().await;
    for (_, token) in tokens.drain() {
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
    tracker.close();
    tracker.wait().await;

    Ok(())
}
