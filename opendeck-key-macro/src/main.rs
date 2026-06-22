use ab_glyph::{FontRef, PxScale};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use image::{DynamicImage, Rgb, RgbImage, codecs::jpeg::JpegEncoder};
use imageproc::drawing::{draw_text_mut, text_size};
use openaction::*;
use std::process::exit;

#[cfg(not(target_os = "windows"))]
use tokio::signal::unix::{SignalKind, signal};

const CANVAS_SIZE: u32 = 256;
const MARGIN: i32 = 16;
const DEFAULT_FONT_SIZE: f32 = 42.0;

static FONT_REGULAR: &[u8] = include_bytes!("../assets/fonts/Regular.ttf");
static FONT_BOLD: &[u8] = include_bytes!("../assets/fonts/Bold.ttf");
static FONT_ITALIC: &[u8] = include_bytes!("../assets/fonts/Italic.ttf");
static FONT_BOLD_ITALIC: &[u8] = include_bytes!("../assets/fonts/BoldItalic.ttf");

/// Alias cortos que el usuario puede escribir -> nombre de tecla que `ydotool` resuelve
/// de verdad (son los nombres `KEY_*` de linux/input-event-codes.h sin el prefijo). Sin
/// esta traducción, alias como "del" o "pgdw" no rompen el comando (ydotool no valida
/// nombres de tecla y siempre devuelve exit 0) pero tampoco hacen nada: hay que mandar el
/// nombre exacto que el binario reconoce.
const KEY_ALIASES: &[(&str, &str)] = &[
    ("del", "Delete"),
    ("delete", "Delete"),
    ("ins", "Insert"),
    ("insert", "Insert"),
    ("pgup", "PageUp"),
    ("pageup", "PageUp"),
    ("pgdn", "PageDown"),
    ("pgdw", "PageDown"),
    ("pagedown", "PageDown"),
    ("home", "Home"),
    ("end", "End"),
    ("esc", "Escape"),
    ("escape", "Escape"),
    ("enter", "Return"),
    ("return", "Return"),
    ("space", "Space"),
    ("tab", "Tab"),
    ("backspace", "Backspace"),
    ("win", "Super"),
    ("meta", "Super"),
    ("cmd", "Super"),
    ("windows", "Super"),
];

/// Formas cortas para mostrar en el ícono de la tecla (no tienen que ser nombres válidos
/// de `ydotool`, solo legibles).
const LABEL_ALIASES: &[(&str, &str)] = &[
    ("del", "Del"),
    ("delete", "Del"),
    ("ins", "Ins"),
    ("insert", "Ins"),
    ("pgup", "PgUp"),
    ("pageup", "PgUp"),
    ("pgdn", "PgDn"),
    ("pgdw", "PgDn"),
    ("pagedown", "PgDn"),
    ("home", "Home"),
    ("end", "End"),
    ("ctrl", "Ctrl"),
    ("control", "Ctrl"),
    ("alt", "Alt"),
    ("shift", "Shift"),
    ("win", "Win"),
    ("meta", "Win"),
    ("cmd", "Win"),
    ("super", "Win"),
    ("windows", "Win"),
    ("esc", "Esc"),
    ("escape", "Esc"),
    ("enter", "Enter"),
    ("return", "Enter"),
    ("space", "Space"),
    ("tab", "Tab"),
    ("backspace", "Bksp"),
];

fn lookup<'a>(table: &'a [(&str, &str)], token: &str) -> Option<&'a str> {
    let lower = token.to_lowercase();
    table.iter().find(|(k, _)| *k == lower).map(|(_, v)| *v)
}

/// Convierte lo que escribió el usuario (ej. "ctrl+pgdw") en lo que `ydotool key` necesita
/// recibir para de verdad mandar esa tecla (ej. "ctrl+PageDown"). Tokens que no están en
/// el diccionario de alias se pasan tal cual: ya son nombres válidos para ydotool (letras,
/// números, símbolos sueltos, F1..F24, o nombres completos como "Delete").
fn translate_combo(combo: &str) -> String {
    combo
        .split('+')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(|t| lookup(KEY_ALIASES, t).map(str::to_string).unwrap_or_else(|| t.to_string()))
        .collect::<Vec<_>>()
        .join("+")
}

/// Texto corto para mostrar sobre el ícono de la tecla (ej. "ctrl+pgdw" -> "Ctrl+PgDn").
fn pretty_label(combo: &str) -> String {
    combo
        .split('+')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(|t| {
            if let Some(label) = lookup(LABEL_ALIASES, t) {
                return label.to_string();
            }
            if t.len() <= 2 && t.to_lowercase().starts_with('f') && t[1..].chars().all(|c| c.is_ascii_digit()) {
                return t.to_uppercase();
            }
            let mut chars = t.chars();
            match chars.next() {
                Some(first) if first.is_alphabetic() => {
                    if t.chars().count() == 1 {
                        first.to_uppercase().collect::<String>()
                    } else {
                        first.to_uppercase().collect::<String>() + &chars.as_str().to_lowercase()
                    }
                }
                _ => t.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

async fn send_combo(combo: &str) {
    if combo.trim().is_empty() {
        return;
    }
    let translated = translate_combo(combo);
    if let Err(e) = std::process::Command::new("ydotool").arg("key").arg(&translated).spawn() {
        log::warn!("No pude simular '{combo}' (traducido: '{translated}'): ¿está instalado ydotool? Error: {e}");
    }
}

fn pick_font(bold: bool, italic: bool) -> FontRef<'static> {
    let bytes = match (bold, italic) {
        (true, true) => FONT_BOLD_ITALIC,
        (true, false) => FONT_BOLD,
        (false, true) => FONT_ITALIC,
        (false, false) => FONT_REGULAR,
    };
    FontRef::try_from_slice(bytes).expect("fuente embebida inválida")
}

/// Escala la imagen para cubrir un cuadrado de `size`x`size` y recorta el sobrante
/// centrado (mismo comportamiento que `background-size: cover`).
fn cover_square(img: DynamicImage, size: u32) -> RgbImage {
    let (w, h) = (img.width().max(1), img.height().max(1));
    let scale = (size as f32 / w as f32).max(size as f32 / h as f32);
    let new_w = ((w as f32 * scale).round() as u32).max(size);
    let new_h = ((h as f32 * scale).round() as u32).max(size);
    let resized = img.resize_exact(new_w, new_h, image::imageops::FilterType::Lanczos3);
    let x = (new_w - size) / 2;
    let y = (new_h - size) / 2;
    resized.crop_imm(x, y, size, size).to_rgb8()
}

fn black_square(size: u32) -> RgbImage {
    RgbImage::from_pixel(size, size, Rgb([0, 0, 0]))
}

/// Parte `label` en líneas que entren en `max_width`, cortando por los separadores
/// naturales del combo ('+'). Si una sola palabra no entra igual se deja (se recorta
/// visualmente antes que perderla).
fn wrap_label(label: &str, font: &FontRef<'static>, scale: PxScale, max_width: i32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in label.split('+') {
        let candidate = if current.is_empty() { word.to_string() } else { format!("{current}+{word}") };
        let (w, _): (u32, u32) = text_size(scale, font, &candidate);
        if current.is_empty() || w as i32 <= max_width {
            current = candidate;
        } else {
            lines.push(current);
            current = word.to_string();
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

/// Dibuja `label` centrado en el canvas, en blanco con un contorno negro simple (8
/// copias desplazadas) para que se lea sobre cualquier imagen de fondo, no solo negro.
fn draw_centered_text(canvas: &mut RgbImage, label: &str, font: &FontRef<'static>, font_size: f32) {
    if label.is_empty() {
        return;
    }
    let scale = PxScale::from(font_size);
    let max_width = canvas.width() as i32 - MARGIN * 2;
    let lines = wrap_label(label, font, scale, max_width);

    let line_height = font_size * 1.2;
    let total_height = line_height * lines.len() as f32;
    let mut y = (canvas.height() as f32 - total_height) / 2.0;

    for line in &lines {
        let (w, _): (u32, u32) = text_size(scale, font, line);
        let x = ((canvas.width() as i32 - w as i32) / 2).max(0);
        let ty = y as i32;

        let outline = Rgb([0u8, 0, 0]);
        for (dx, dy) in [(-2, -2), (-2, 0), (-2, 2), (0, -2), (0, 2), (2, -2), (2, 0), (2, 2)] {
            draw_text_mut(canvas, outline, x + dx, ty + dy, scale, font, line);
        }
        draw_text_mut(canvas, Rgb([255u8, 255, 255]), x, ty, scale, font, line);
        y += line_height;
    }
}

/// Genera el ícono completo de la tecla: imagen de fondo (la que subió el usuario, o negro
/// liso) + el nombre del combo encima, en el tamaño/estilo elegidos. Devuelve una data URL
/// JPEG lista para `set_image`.
fn render_icon(combo: &str, icon_b64: Option<&str>, font_size: f32, bold: bool, italic: bool) -> Option<String> {
    let mut canvas = icon_b64
        .and_then(|b64| BASE64.decode(b64).ok())
        .and_then(|bytes| image::load_from_memory(&bytes).ok())
        .map(|img| cover_square(img, CANVAS_SIZE))
        .unwrap_or_else(|| black_square(CANVAS_SIZE));

    let label = pretty_label(combo);
    let font = pick_font(bold, italic);
    let clamped_size = font_size.clamp(12.0, 96.0);
    draw_centered_text(&mut canvas, &label, &font, clamped_size);

    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 90)
        .encode_image(&DynamicImage::ImageRgb8(canvas))
        .ok()?;
    Some(format!("data:image/jpeg;base64,{}", BASE64.encode(&jpeg)))
}

async fn update_icon(context: &str, settings: &serde_json::Value, outbound: &mut OutboundEventManager) {
    let combo = settings.get("combo").and_then(|v| v.as_str()).unwrap_or("");
    let icon_b64 = settings.get("iconData").and_then(|v| v.as_str());
    let font_size = settings
        .get("fontSize")
        .and_then(|v| v.as_f64())
        .unwrap_or(DEFAULT_FONT_SIZE as f64) as f32;
    let bold = settings.get("bold").and_then(|v| v.as_bool()).unwrap_or(true);
    let italic = settings.get("italic").and_then(|v| v.as_bool()).unwrap_or(false);

    // Versiones viejas (1.0.0) usaban setTitle para mostrar el nombre; ese título queda
    // guardado en el perfil del dispositivo y, si no se limpia, se sigue dibujando encima
    // de la imagen (que ya tiene el texto adentro), duplicando la palabra una grande y otra
    // chica superpuestas. Lo limpiamos siempre, sin importar qué versión lo haya dejado.
    if let Err(e) = outbound.set_title(context.to_string(), None, None).await {
        log::warn!("set_title (limpieza) falló para {context}: {e}");
    }

    if let Some(data_url) = render_icon(combo, icon_b64, font_size, bold, italic) {
        if let Err(e) = outbound.set_image(context.to_string(), Some(data_url), None).await {
            log::warn!("set_image falló para {context}: {e}");
        }
    }
}

struct GlobalEventHandler {}
impl openaction::GlobalEventHandler for GlobalEventHandler {}

struct ActionEventHandler {}
impl openaction::ActionEventHandler for ActionEventHandler {
    /// Al pulsar la tecla: traduce el combo escrito por el usuario y lo manda con ydotool.
    async fn key_down(&self, event: KeyEvent, _outbound: &mut OutboundEventManager) -> EventHandlerResult {
        let combo = event.payload.settings.get("combo").and_then(|v| v.as_str()).unwrap_or("");
        send_combo(combo).await;
        Ok(())
    }

    /// La tecla aparece (se asigna la acción, se carga el perfil): renderiza el ícono con
    /// los settings actuales.
    async fn will_appear(&self, event: AppearEvent, outbound: &mut OutboundEventManager) -> EventHandlerResult {
        update_icon(&event.context, &event.payload.settings, outbound).await;
        Ok(())
    }

    /// El property inspector guardó settings (combo, ícono propio, tamaño, bold/italic):
    /// re-renderiza el ícono en vivo, sin esperar a que se vuelva a abrir la tecla.
    async fn did_receive_settings(
        &self,
        event: DidReceiveSettingsEvent,
        outbound: &mut OutboundEventManager,
    ) -> EventHandlerResult {
        update_icon(&event.context, &event.payload.settings, outbound).await;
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
