use image::codecs::bmp::BmpEncoder;
use image::imageops::FilterType;
use image::{ColorType, DynamicImage, GenericImageView, ImageError};
use std::sync::LazyLock;

use crate::error::MirajazzError;
use crate::types::{ImageFormat, ImageMirroring, ImageMode, ImageRotation};

/// Submuestreo de croma. DEFAULT 4:4:4. CONFIRMADO en hardware con prueba controlada (mismo
/// yahoo, misma q90, mismo tamaño 3 chunks): 4:4:4 sale PERFECTO, 4:2:0 se CORTA + glitch.
/// O sea el firmware necesita 4:4:4 con nuestro encoder (mozjpeg); el 4:2:0 lo rompe. (La app
/// oficial usa 4:2:0 del navegador, que es un stream distinto al de mozjpeg; no nos sirve.)
/// Forzar 4:2:0 con K1PRO_CHROMA420=1 (solo para fotos, bajo tu riesgo).
static JPEG_CHROMA_420: LazyLock<bool> = LazyLock::new(|| {
    match std::env::var("K1PRO_CHROMA420").ok().as_deref() {
        Some("1") | Some("true") | Some("yes") => true, // forzar 4:2:0
        _ => false,                                      // DEFAULT 4:4:4
    }
});

/// Calidad JPEG inicial (0-100). Default 70. CONFIRMADO en hardware: el contenido detallado
/// (reloj, monitor de temperatura, iconos con texto/líneas finas) se DESFASA a q90 pero sale
/// bien a q70 (la calidad más baja suaviza la alta frecuencia que el firmware no digiere). Los
/// logos suaves (yahoo, defaults) siguen viéndose bien a q70. El loop adaptativo baja MÁS desde
/// acá si hace falta por tamaño. Ajustable: K1PRO_JPEG_QUALITY (subila a 90 si querés logos más
/// nítidos, pero el contenido con texto fino va a desfasar).
static JPEG_QUALITY: LazyLock<f32> = LazyLock::new(|| {
    std::env::var("K1PRO_JPEG_QUALITY")
        .ok()
        .and_then(|s| s.trim().parse::<f32>().ok())
        .map(|q| q.clamp(5.0, 100.0))
        .unwrap_or(70.0)
});

/// Tamaño MÁXIMO de JPEG que el firmware del K1 Pro acepta sin cortar (~3 chunks de 1024 B).
/// CONFIRMADO en hardware: imágenes ≤3 chunks (≤~3072 B) salen completas; ≥4 chunks se cortan,
/// sin importar subsampling/calidad/timing. 2900 B deja todo el frame bajo 3 chunks con margen.
/// Ajustable: K1PRO_JPEG_MAX_BYTES.
static JPEG_MAX_BYTES: LazyLock<usize> = LazyLock::new(|| {
    std::env::var("K1PRO_JPEG_MAX_BYTES")
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(2900)
});

/// Un encode mozjpeg baseline a calidad fija.
fn encode_jpeg_once(rgb: &[u8], w: u16, h: u16, quality: f32, chroma_420: bool) -> Result<Vec<u8>, String> {
    std::panic::catch_unwind(|| {
        let mut comp = mozjpeg::Compress::new(mozjpeg::ColorSpace::JCS_RGB);
        comp.set_fastest_defaults(); // perfil libjpeg clásico = BASELINE
        comp.set_size(w as usize, h as usize);
        comp.set_quality(quality);
        if !chroma_420 {
            // 4:4:4: croma a resolución completa
            comp.set_chroma_sampling_pixel_sizes((1, 1), (1, 1));
        }
        // else: mozjpeg usa 4:2:0 por defecto
        let mut comp = comp
            .start_compress(Vec::new())
            .map_err(|e| format!("mozjpeg start: {e}"))?;
        comp.write_scanlines(rgb)
            .map_err(|e| format!("mozjpeg write: {e}"))?;
        comp.finish().map_err(|e| format!("mozjpeg finish: {e}"))
    })
    .map_err(|_| "mozjpeg panic".to_string())?
}

/// Codifica RGB a JPEG baseline BAJANDO la calidad hasta que entra en el presupuesto del
/// firmware (JPEG_MAX_BYTES, ~3 chunks). El firmware corta los JPEG más grandes, así que
/// preferimos un poco menos de calidad antes que una imagen cortada. Devuelve el primero que
/// entra; si ninguno entra, el más chico (mejor que nada).
fn encode_jpeg_mozjpeg(rgb: &[u8], w: u16, h: u16) -> Result<Vec<u8>, String> {
    let chroma_420 = *JPEG_CHROMA_420;
    let budget = *JPEG_MAX_BYTES;
    let start = *JPEG_QUALITY;

    // Escalera de calidad: arranca en la configurada, luego 90,80,...,20 (sin pasarse del techo).
    let mut ladder: Vec<f32> = [start, 90.0, 80.0, 70.0, 60.0, 50.0, 40.0, 30.0, 20.0]
        .into_iter()
        .filter(|&q| q <= start)
        .collect();
    ladder.sort_by(|a, b| b.partial_cmp(a).unwrap());
    ladder.dedup();

    let mut best: Option<Vec<u8>> = None;
    for q in ladder {
        let buf = encode_jpeg_once(rgb, w, h, q, chroma_420)?;
        let len = buf.len();
        let smaller = best.as_ref().map(|b| len < b.len()).unwrap_or(true);
        if smaller {
            best = Some(buf);
        }
        if len <= budget {
            return Ok(best.unwrap());
        }
    }
    eprintln!("images: jpeg no entró en {budget} B ni a baja calidad; mando el más chico");
    best.ok_or_else(|| "no jpeg produced".to_string())
}

fn convert_image_with_format_impl(
    image_format: ImageFormat,
    image: DynamicImage,
) -> Result<Vec<u8>, ImageError> {
    // Ensuring size of the image
    let (ws, hs) = image_format.size;

    // Filtro de resize. DEFAULT Lanczos3 (suave). OpenDeck manda iconos de 144×144; bajarlos a
    // 64×64 con NEAREST (ratio 2.25×, no-entero) genera aliasing/bordes con alias = alta
    // frecuencia que el firmware glitchea. Un filtro suave lo evita en cualquier ratio.
    // (NEAREST andaba con yahoo2.png 512→64 porque es ratio entero 8×, limpio.)
    // Override: K1PRO_RESIZE=nearest|triangle|catmullrom|gaussian|lanczos3
    let filter = match std::env::var("K1PRO_RESIZE").ok().as_deref() {
        Some("nearest") => FilterType::Nearest,
        Some("triangle") => FilterType::Triangle,
        Some("catmullrom") => FilterType::CatmullRom,
        Some("gaussian") => FilterType::Gaussian,
        _ => FilterType::Lanczos3,
    };
    let image = image.resize_exact(ws as u32, hs as u32, filter);

    // Applying rotation
    let image = match image_format.rotation {
        ImageRotation::Rot0 => image,
        ImageRotation::Rot90 => image.rotate90(),
        ImageRotation::Rot180 => image.rotate180(),
        ImageRotation::Rot270 => image.rotate270(),
    };

    // Applying mirroring
    let image = match image_format.mirror {
        ImageMirroring::None => image,
        ImageMirroring::X => image.fliph(),
        ImageMirroring::Y => image.flipv(),
        ImageMirroring::Both => image.fliph().flipv(),
    };

    // Alpha handling (v9): si tiene transparencia, componer sobre NEGRO
    let image = if image.color() == image::ColorType::Rgba8 {
        let rgba = image.into_rgba8();
        let (w, h) = rgba.dimensions();
        let mut rgb = image::ImageBuffer::new(w, h);
        for (x, y, pixel) in rgba.enumerate_pixels() {
            let alpha = pixel[3] as f32 / 255.0;
            let r = (pixel[0] as f32 * alpha) as u8;
            let g = (pixel[1] as f32 * alpha) as u8;
            let b = (pixel[2] as f32 * alpha) as u8;
            rgb.put_pixel(x, y, image::Rgb([r, g, b]));
        }
        image::DynamicImage::ImageRgb8(rgb)
    } else {
        image
    };

    let image_data = image.into_rgb8().to_vec();

    // Encoding image
    match image_format.mode {
        ImageMode::None => Ok(vec![]),
        ImageMode::BMP => {
            let mut buf = Vec::new();
            let mut encoder = BmpEncoder::new(&mut buf);
            encoder.encode(&image_data, ws as u32, hs as u32, ColorType::Rgb8.into())?;
            Ok(buf)
        }
        ImageMode::JPEG => {
            // mozjpeg (libjpeg real), baseline, igual que la app oficial del K1 Pro.
            let buf = encode_jpeg_mozjpeg(&image_data, ws as u16, hs as u16).map_err(|m| {
                ImageError::Encoding(image::error::EncodingError::new(
                    image::error::ImageFormatHint::Unknown,
                    m,
                ))
            })?;
            Ok(buf)
        }
    }
}

/// Converts image into image data depending on provided image format
pub async fn convert_image_with_format(
    image_format: ImageFormat,
    image: DynamicImage,
) -> Result<Vec<u8>, ImageError> {
    tokio::task::block_in_place(move || convert_image_with_format_impl(image_format, image))
}

/// Rect to be used when trying to send image to lcd screen
pub struct ImageRect {
    /// Width of the image
    pub w: u16,

    /// Height of the image
    pub h: u16,

    /// Data of the image row by row as RGB
    pub data: Vec<u8>,
}

impl ImageRect {
    /// Converts image to image rect
    pub fn from_image(image: DynamicImage) -> Result<ImageRect, MirajazzError> {
        let (image_w, image_h) = image.dimensions();

        let image_data = image.into_rgb8().to_vec();

        let buf = encode_jpeg_mozjpeg(&image_data, image_w as u16, image_h as u16)
            .map_err(|m| {
                MirajazzError::ImageError(ImageError::Encoding(
                    image::error::EncodingError::new(image::error::ImageFormatHint::Unknown, m),
                ))
            })?;

        Ok(ImageRect {
            w: image_w as u16,
            h: image_h as u16,
            data: buf,
        })
    }
}
