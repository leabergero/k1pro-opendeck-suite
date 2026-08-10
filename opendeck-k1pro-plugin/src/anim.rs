//! Animaciones RGB por software para el anillo del K1 Pro.
//!
//! Los efectos del FIRMWARE (LMOD) los corre el propio teclado; acá van los efectos que
//! requieren animar el color/brillo global en el tiempo desde el host (arcoíris suave, fuego,
//! sirena, etc.). Cada uno es un loop que manda comandos CRT y se corta con un CancellationToken.
//! Portados de `k1pro_fx.py`.

use std::time::Duration;
use tokio_util::sync::CancellationToken;

use crate::DEVICES;

// ---------------------------------------------------------------------------
// Helpers de color / device
// ---------------------------------------------------------------------------
fn hsv2rgb(h: f32, s: f32, v: f32) -> (u8, u8, u8) {
    let h = ((h % 360.0) + 360.0) % 360.0;
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (
        ((r + m) * 255.0) as u8,
        ((g + m) * 255.0) as u8,
        ((b + m) * 255.0) as u8,
    )
}

fn lerp(c1: (u8, u8, u8), c2: (u8, u8, u8), t: f32) -> (u8, u8, u8) {
    let f = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t) as u8;
    (f(c1.0, c2.0), f(c1.1, c2.1), f(c1.2, c2.2))
}

/// Manda un color propio (monocromo) al anillo tomando el lock de DEVICES un instante.
async fn color(id: &str, r: u8, g: u8, b: u8) {
    if let Some(dev) = DEVICES.read().await.get(id) {
        let _ = dev.set_ring_color(r, g, b).await;
    }
}

async fn bright(id: &str, b: u8) {
    if let Some(dev) = DEVICES.read().await.get(id) {
        let _ = dev.set_ring_brightness(b).await;
    }
}

async fn mode(id: &str, m: u8) {
    if let Some(dev) = DEVICES.read().await.get(id) {
        let _ = dev.set_ring_effect(m).await;
    }
}

/// Duerme `ms` o corta antes si se cancela. Devuelve true si hay que terminar.
async fn nap(token: &CancellationToken, ms: u64) -> bool {
    tokio::select! {
        _ = tokio::time::sleep(Duration::from_millis(ms)) => false,
        _ = token.cancelled() => true,
    }
}

/// Recorre una lista de colores con transición suave (para neón/miami).
async fn cycle_smooth(id: &str, colors: &[(u8, u8, u8)], seg_ms: u64, token: &CancellationToken) {
    let step_ms = 50u64;
    let steps = (seg_ms / step_ms).max(1);
    let n = colors.len();
    let mut i = 0usize;
    loop {
        let (c1, c2) = (colors[i % n], colors[(i + 1) % n]);
        for s in 0..steps {
            let (r, g, b) = lerp(c1, c2, s as f32 / steps as f32);
            color(id, r, g, b).await;
            if nap(token, step_ms).await {
                return;
            }
        }
        i += 1;
    }
}

// ---------------------------------------------------------------------------
// Aplicar un efecto de FIRMWARE:
//   - `fx`: color del efecto (COLOR). None = paleta multicolor rainbow (sw=0);
//     Some(rgb) = color propio (sw=1).
// NOTA: NO existe capa de fondo/letras separada en este teclado: BASECO es INERTE en
// el firmware 5548:1025 (barrido k1pro_letras_test2 2026-07-19: nunca pintó nada; el
// "fondo azul" de fuegos era el fondo nativo del efecto). Una sola capa global de color.
// ---------------------------------------------------------------------------
pub async fn apply_firmware(device_id: &str, lmod: u8, fx: Option<(u8, u8, u8)>) {
    // ORDEN VALIDADO EN HARDWARE (test k1pro_baseco_test 2026-07-19):
    //   - COLOR solo aplica con el efecto YA corriendo; mandarlo antes del LMOD o en
    //     ráfaga se pierde (C1=NO del test). LMOD primero, pausa, color después.
    //   - El color propio persiste al cambiar de efecto (B1=SÍ).
    if let Some(dev) = DEVICES.read().await.get(device_id) {
        let _ = dev.set_ring_brightness(100).await;
        let _ = dev.set_ring_speed(3).await;
        let _ = dev.set_ring_effect(lmod).await;
    }
    tokio::time::sleep(Duration::from_millis(250)).await;
    if let Some(dev) = DEVICES.read().await.get(device_id) {
        match fx {
            Some((r, g, b)) => {
                let _ = dev.set_ring_color_sw(0x01, r, g, b).await; // sw=1 -> color propio
            }
            None => {
                let _ = dev.set_ring_color_sw(0x00, 255, 0, 0).await; // sw=0 -> paleta rainbow
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Efecto de firmware con el COLOR alternando entre dos colores por software
// (COLOR sw=1, cada 1.5 s). No hay capa de fondo: BASECO es inerte en este firmware.
// ---------------------------------------------------------------------------
pub async fn run_two_color(
    lmod: u8,
    ca: (u8, u8, u8),
    cb: (u8, u8, u8),
    device_id: String,
    token: CancellationToken,
) {
    let id = device_id.as_str();
    // Si nos cancelaron antes de arrancar (pulsación siguiente ya entró), no tocar nada.
    if token.is_cancelled() {
        return;
    }
    log::info!("two_color START lmod={} A={:?} B={:?}", lmod, ca, cb);
    // Orden validado en hardware: LMOD primero y el color con el efecto corriendo (si va
    // antes o en ráfaga, el firmware lo pierde). Ver apply_firmware.
    bright(id, 100).await;
    if let Some(dev) = DEVICES.read().await.get(id) {
        let _ = dev.set_ring_speed(3).await;
    }
    mode(id, lmod).await;
    if nap(&token, 300).await {
        return;
    }
    color(id, ca.0, ca.1, ca.2).await; // sw=1 (color propio)

    let mut use_b = false;
    loop {
        if nap(&token, 1500).await {
            log::info!("two_color FIN lmod={}", lmod);
            return;
        }
        use_b = !use_b;
        let c = if use_b { cb } else { ca };
        color(id, c.0, c.1, c.2).await;
    }
}

// ---------------------------------------------------------------------------
// Efectos software (loops). id según pi/anim-v5.html.
// ---------------------------------------------------------------------------
pub async fn run_soft(soft_id: u32, device_id: String, token: CancellationToken) {
    // Si nos cancelaron antes de arrancar (pulsación siguiente ya entró), no tocar nada.
    if token.is_cancelled() {
        return;
    }
    log::info!("run_soft {} START", soft_id);
    run_soft_inner(soft_id, device_id, token).await;
    log::info!("run_soft {} FIN", soft_id);
}

async fn run_soft_inner(soft_id: u32, device_id: String, token: CancellationToken) {
    let id = device_id.as_str();
    // Base: modo estático + brillo full, para que el color global se vea parejo.
    mode(id, 0).await;
    bright(id, 100).await;

    match soft_id {
        1 => {
            // Arcoíris suave: barre el espectro.
            let mut h = 0f32;
            loop {
                let (r, g, b) = hsv2rgb(h, 1.0, 1.0);
                color(id, r, g, b).await;
                if nap(&token, 50).await {
                    return;
                }
                h = (h + 4.0) % 360.0;
            }
        }
        2 => {
            // Bandera Argentina: pulsa celeste <-> blanco.
            let seq = [(0x75u8, 0xAAu8, 0xDBu8), (255, 255, 255)];
            let mut i = 0usize;
            loop {
                color(id, seq[i % 2].0, seq[i % 2].1, seq[i % 2].2).await;
                if nap(&token, 900).await {
                    return;
                }
                i += 1;
            }
        }
        3 => {
            // Latido: pulso rojo con brillo subiendo/bajando.
            color(id, 255, 0, 40).await;
            loop {
                for b in (10..100).step_by(6).chain((10..100).step_by(6).rev()) {
                    bright(id, b).await;
                    if nap(&token, 30).await {
                        return;
                    }
                }
                if nap(&token, 250).await {
                    return;
                }
            }
        }
        4 => {
            // Fuego: parpadeo cálido.
            let pal = [
                (255u8, 40u8, 0u8),
                (255, 90, 0),
                (255, 140, 0),
                (200, 20, 0),
                (255, 180, 20),
            ];
            let mut seed = 0x1234u32;
            loop {
                seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
                let c = pal[(seed >> 16) as usize % pal.len()];
                color(id, c.0, c.1, c.2).await;
                if nap(&token, 90).await {
                    return;
                }
            }
        }
        5 => {
            // Sirena policial: azul/rojo alternando con negro breve.
            let seq = [
                (0u8, 0u8, 255u8),
                (0, 0, 255),
                (0, 0, 255),
                (0, 0, 0),
                (255, 0, 0),
                (255, 0, 0),
                (255, 0, 0),
                (0, 0, 0),
            ];
            let mut i = 0usize;
            loop {
                let c = seq[i % seq.len()];
                color(id, c.0, c.1, c.2).await;
                if nap(&token, 35).await {
                    return;
                }
                i += 1;
            }
        }
        6 => {
            // Océano: cyan <-> azul ondulando.
            let mut t = 0f32;
            loop {
                let h = 180.0 + 40.0 * t.sin();
                let (r, g, b) = hsv2rgb(h, 0.9, 0.9);
                color(id, r, g, b).await;
                if nap(&token, 60).await {
                    return;
                }
                t += 0.15;
            }
        }
        7 => {
            // Estroboscópico: blanco parpadeando (alterna brillo 100/0).
            color(id, 255, 255, 255).await;
            let mut on = true;
            loop {
                bright(id, if on { 100 } else { 0 }).await;
                if nap(&token, 12).await {
                    return;
                }
                on = !on;
            }
        }
        8 => {
            // Tormenta: fondo azul noche con relámpagos blancos aleatorios.
            let mut seed = 0xBEEFu32;
            loop {
                seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
                if (seed >> 20) % 100 < 22 {
                    bright(id, 100).await;
                    color(id, 255, 255, 255).await;
                    if nap(&token, 28).await {
                        return;
                    }
                    color(id, 210, 210, 255).await;
                    if nap(&token, 22).await {
                        return;
                    }
                } else {
                    bright(id, 35).await;
                    color(id, 8, 8, 60).await;
                    if nap(&token, 55).await {
                        return;
                    }
                }
            }
        }
        9 => {
            // Fiesta disco: color saturado aleatorio.
            let mut seed = 0x0D15C0u32;
            loop {
                seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
                let (r, g, b) = hsv2rgb((seed >> 16) as f32 % 360.0, 1.0, 1.0);
                color(id, r, g, b).await;
                if nap(&token, 120).await {
                    return;
                }
            }
        }
        10 => {
            // Amanecer/atardecer: noche azul <-> día naranja.
            let mut t = 0f32;
            loop {
                let phase = (t.sin() + 1.0) / 2.0;
                let h = 240.0 - phase * 210.0;
                let (r, g, b) = hsv2rgb(h, 0.85, 0.4 + phase * 0.6);
                color(id, r, g, b).await;
                if nap(&token, 60).await {
                    return;
                }
                t += 0.03;
            }
        }
        11 => {
            // Neón cyberpunk: magenta <-> cyan suave.
            cycle_smooth(id, &[(255, 0, 150), (0, 255, 255)], 1600, &token).await;
        }
        12 => {
            // Miami: aqua, verde pastel, amarillo, magenta suave.
            cycle_smooth(
                id,
                &[(0, 190, 200), (150, 235, 175), (255, 215, 0), (255, 0, 180)],
                1300,
                &token,
            )
            .await;
        }
        13 => {
            // Bandera banda diagonal: banda barriendo (LMOD 8) alternando celeste/blanco.
            // (Sin letras de otro color: el firmware no tiene capa de fondo — BASECO inerte.)
            run_two_color(
                8,
                (0x75, 0xAA, 0xDB),
                (255, 255, 255),
                device_id.clone(),
                token,
            )
            .await;
        }
        _ => {}
    }
}
