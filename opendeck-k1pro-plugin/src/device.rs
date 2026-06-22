use data_url::DataUrl;
use image::load_from_memory_with_format;
use mirajazz::{device::Device, error::MirajazzError, state::DeviceStateUpdate};
use openaction::{OUTBOUND_EVENT_MANAGER, SetImageEvent};
use tokio_util::sync::CancellationToken;

use crate::{
    DEVICES, STANDALONE, TOKENS,
    inputs::opendeck_to_device,
    mappings::{
        COL_COUNT, CandidateDevice, DEVICE_TYPE, ENCODER_COUNT, KEY_COUNT, Kind, ROW_COUNT,
        get_image_format_for_key,
    },
};

/// Envía el handshake CRT completo que el firmware V3 del K1 Pro necesita para salir de
/// standalone y entregar el control al software. mirajazz solo manda DIS+LIG en su
/// initialize(), que NO alcanza para este firmware; replicamos aquí la secuencia que
/// confirmamos por captura USB (wake/DIS/LIG/.../WEB 01/.../CONNECT).
async fn crt_full_handshake(device: &Device, brightness: u8) -> Result<(), MirajazzError> {
    // helper: arma payload CRT con report-id 0x00 + "CRT" 00 00 + opcode + params
    async fn crt(device: &Device, op: &[u8], params: &[u8]) -> Result<(), MirajazzError> {
        let mut buf: Vec<u8> = vec![0x04, 0x43, 0x52, 0x54, 0x00, 0x00];
        buf.extend_from_slice(op);
        buf.extend_from_slice(params);
        device.write_extended_data(&mut buf).await
    }
    async fn empty(device: &Device) -> Result<(), MirajazzError> {
        let mut buf: Vec<u8> = vec![0x04];
        device.write_extended_data(&mut buf).await
    }

    let b = brightness.min(100);

    crt(device, b"wake", &[]).await?;
    crt(device, b"DIS", &[]).await?;
    crt(device, b"LIG", &[0x00, 0x00, b]).await?;
    crt(device, b"QUCMD", &[0x1f, 0x11, 0x00, 0x11, 0x00, 0x11]).await?;
    crt(device, b"CPOS", &[0x00, 0x57]).await?;
    crt(device, b"LIG", &[0x00, 0x00, b]).await?;
    crt(device, b"STP", &[]).await?;
    crt(device, b"INFO", &[]).await?;
    crt(device, b"STP", &[]).await?;
    crt(device, b"wake", &[]).await?;
    crt(device, b"STP", &[]).await?;
    crt(device, b"WEB", &[0x00, 0x00, 0x01]).await?;
    crt(device, b"LAYER", &[]).await?; empty(device).await?;
    crt(device, b"TEST", &[]).await?;
    crt(device, b"GCRC", &[]).await?;
    crt(device, b"QLDMP", &[]).await?;
    crt(device, b"INFO", &[]).await?;
    crt(device, b"RGBS", &[]).await?; empty(device).await?;
    crt(device, b"COLOR", &[0x01, 0xff, 0xff, 0x00, 0x00, 0x3c, 0xff, 0xff]).await?;
    crt(device, b"RGBS", &[]).await?; empty(device).await?;
    crt(device, b"CONNECT", &[]).await?;               // toma control de las teclas
    crt(device, b"RGBS", &[]).await?; empty(device).await?;
    crt(device, b"RGBS", &[]).await?; empty(device).await?;
    crt(device, b"wake", &[]).await?;
    crt(device, b"WEB", &[0x00, 0x00, 0x00]).await?;
    crt(device, b"CLE", &[0x00, 0x00, 0x00, 0xff]).await?;
    crt(device, b"STP", &[]).await?;

    Ok(())
}

/// Parsea un color hex "rrggbb" (o "#rrggbb") a (r,g,b).
fn parse_hex_rgb(s: &str) -> Option<(u8, u8, u8)> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some((r, g, b))
}

/// Aplica la configuración RGB del anillo desde variables de entorno (solo las que estén
/// seteadas). Pensado para fijar el RGB al arrancar/handshake sin recompilar:
///   K1PRO_RGB_BRIGHT=0..100   K1PRO_RGB_COLOR=rrggbb   K1PRO_RGB_EFFECT=0..15
///   K1PRO_RGB_SPEED=N         K1PRO_RGB_BASE=rrggbb
/// Estos mismos comandos quedan disponibles como métodos del Device para enganchar acciones
/// de OpenDeck más adelante (set_ring_color/effect/speed/brightness/base).
async fn apply_rgb_config(device: &Device) {
    if let Ok(v) = std::env::var("K1PRO_RGB_BRIGHT") {
        if let Ok(b) = v.trim().parse::<u8>() {
            if let Err(e) = device.set_ring_brightness(b).await {
                log::warn!("RGB brillo falló: {e}");
            }
        }
    }
    if let Ok(v) = std::env::var("K1PRO_RGB_EFFECT") {
        if let Ok(m) = v.trim().parse::<u8>() {
            if let Err(e) = device.set_ring_effect(m).await {
                log::warn!("RGB efecto falló: {e}");
            }
        }
    }
    if let Ok(v) = std::env::var("K1PRO_RGB_SPEED") {
        if let Ok(s) = v.trim().parse::<u8>() {
            if let Err(e) = device.set_ring_speed(s).await {
                log::warn!("RGB velocidad falló: {e}");
            }
        }
    }
    if let Ok(v) = std::env::var("K1PRO_RGB_COLOR") {
        if let Some((r, g, b)) = parse_hex_rgb(&v) {
            if let Err(e) = device.set_ring_color(r, g, b).await {
                log::warn!("RGB color falló: {e}");
            }
        } else {
            log::warn!("K1PRO_RGB_COLOR inválido (esperaba rrggbb): {v}");
        }
    }
    if let Ok(v) = std::env::var("K1PRO_RGB_BASE") {
        if let Some((r, g, b)) = parse_hex_rgb(&v) {
            if let Err(e) = device.set_ring_base(r, g, b).await {
                log::warn!("RGB color de fondo falló: {e}");
            }
        } else {
            log::warn!("K1PRO_RGB_BASE inválido (esperaba rrggbb): {v}");
        }
    }
}

/// Manda solo "CRT DIS": el firmware corta el control por software y vuelve a standalone.
async fn send_dis(device: &Device) -> Result<(), MirajazzError> {
    let mut buf: Vec<u8> = vec![0x04, 0x43, 0x52, 0x54, 0x00, 0x00, b'D', b'I', b'S'];
    device.write_extended_data(&mut buf).await
}

/// Initializes a device and listens for events
pub async fn device_task(candidate: CandidateDevice, token: CancellationToken) {
    log::info!("Running device task for {:?}", candidate);

    // Wrap in a closure so we can use `?` operator
    let device = async || -> Result<Device, MirajazzError> {
        let device = connect(&candidate).await?;

        // Disparamos primero el initialize() interno de mirajazz (manda su DIS+LIG y marca
        // el device como inicializado), para que no vuelva a inyectar esos comandos en medio
        // de nuestra secuencia. set_brightness fuerza ese initialize().
        device.set_brightness(80).await?;

        // El firmware V3 (CRT) necesita el handshake completo para salir de standalone.
        crt_full_handshake(&device, 80).await?;
        // Respiro: si la primera imagen llega justo tras el handshake, el firmware aún no
        // está listo y se pierde (queda negra). Una pausa corta lo evita.
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;

        // RGB del anillo desde env (K1PRO_RGB_*), si está configurado.
        apply_rgb_config(&device).await;

        device.clear_all_button_images().await?;
        device.flush().await?;

        Ok(device)
    }()
    .await;

    let device: Device = match device {
        Ok(device) => device,
        Err(err) => {
            handle_error(&candidate.id, err).await;

            log::error!(
                "Had error during device init, finishing device task: {:?}",
                candidate
            );

            return;
        }
    };

    log::info!("Registering device {}", candidate.id);
    if let Some(outbound) = OUTBOUND_EVENT_MANAGER.lock().await.as_mut() {
        outbound
            .register_device(
                candidate.id.clone(),
                candidate.kind.human_name(),
                ROW_COUNT as u8,
                COL_COUNT as u8,
                ENCODER_COUNT as u8,
                DEVICE_TYPE,
            )
            .await
            .unwrap();
    }

    DEVICES.write().await.insert(candidate.id.clone(), device);
    STANDALONE.write().await.insert(candidate.id.clone(), false);

    tokio::select! {
        _ = device_events_task(&candidate) => {},
        _ = keepalive_task(&candidate.id) => {},
        _ = token.cancelled() => {}
    };

    log::info!("Shutting down device {:?}", candidate);

    if let Some(device) = DEVICES.read().await.get(&candidate.id) {
        device.shutdown().await.ok();
    }

    log::info!("Device task finished for {:?}", candidate);
}

/// Handles errors, returning true if should continue, returning false if an error is fatal
pub async fn handle_error(id: &String, err: MirajazzError) -> bool {
    log::error!("Device {} error: {}", id, err);

    // Some errors are not critical and can be ignored without sending disconnected event
    if matches!(err, MirajazzError::ImageError(_) | MirajazzError::BadData) {
        return true;
    }

    log::info!("Deregistering device {}", id);
    if let Some(outbound) = OUTBOUND_EVENT_MANAGER.lock().await.as_mut() {
        outbound.deregister_device(id.clone()).await.unwrap();
    }

    log::info!("Cancelling tasks for device {}", id);
    if let Some(token) = TOKENS.read().await.get(id) {
        token.cancel();
    }

    log::info!("Removing device {} from the list", id);
    DEVICES.write().await.remove(id);
    STANDALONE.write().await.remove(id);

    log::info!("Finished clean-up for {}", id);

    false
}

pub async fn connect(candidate: &CandidateDevice) -> Result<Device, MirajazzError> {
    let result = Device::connect(
        &candidate.dev,
        candidate.kind.protocol_version(),
        KEY_COUNT,
        ENCODER_COUNT,
    )
    .await;

    match result {
        Ok(device) => Ok(device),
        Err(e) => {
            log::error!("Error while connecting to device: {e}");

            Err(e)
        }
    }
}

/// Mantiene viva la conexión enviando CONNECT periódicamente (el firmware V3 lo requiere,
/// si no, vuelve a su menú standalone a los pocos segundos).
async fn keepalive_task(id: &String) {
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(2));
    interval.tick().await; // el primer tick es inmediato, lo descartamos
    loop {
        interval.tick().await;

        // En standalone no mandamos CONNECT (dejaríamos el control al firmware),
        // pero el task sigue vivo para reanudar cuando se vuelva a software.
        if STANDALONE.read().await.get(id).copied().unwrap_or(false) {
            continue;
        }

        let devices = DEVICES.read().await;
        match devices.get(id) {
            Some(device) => {
                if let Err(e) = device.keep_alive().await {
                    log::warn!("keepalive falló para {}: {}", id, e);
                    return;
                }
            }
            None => return,
        }
    }
}

/// Pasa el device a modo STANDALONE: marca el modo y manda DIS. El keepalive deja de
/// mandar CONNECT (lo chequea por el flag), así que el firmware se queda en sus menús.
async fn go_standalone(id: &str) {
    STANDALONE.write().await.insert(id.to_string(), true);
    if let Some(device) = DEVICES.read().await.get(id) {
        if let Err(e) = send_dis(device).await {
            log::warn!("No se pudo mandar DIS a {}: {}", id, e);
        }
    }
    log::info!("Device {} → STANDALONE", id);
}

/// Vuelve el device a modo SOFTWARE: rehace el handshake CRT, limpia, reactiva el keepalive
/// y fuerza a OpenDeck a reenviar las imágenes (deregister + register).
async fn go_software(candidate: &CandidateDevice) {
    // 1) Rehacer handshake mientras seguimos marcados como standalone (para que el keepalive
    //    no interfiera en medio de la secuencia).
    if let Some(device) = DEVICES.read().await.get(&candidate.id) {
        if let Err(e) = crt_full_handshake(device, 80).await {
            log::warn!("Handshake al volver a software falló: {}", e);
        }
        // Respiro tras el handshake (igual que en el connect inicial): evita que el primer
        // redibujo se pierda por llegar antes de que el firmware esté listo.
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        apply_rgb_config(device).await;
        device.clear_all_button_images().await.ok();
        device.flush().await.ok();
    }

    // 2) Marcar software -> el keepalive vuelve a mandar CONNECT y set_image deja de saltearse.
    STANDALONE.write().await.insert(candidate.id.clone(), false);

    // 3) Forzar redibujo: deregister + register hace que OpenDeck reenvíe las imágenes del perfil.
    if let Some(outbound) = OUTBOUND_EVENT_MANAGER.lock().await.as_mut() {
        outbound.deregister_device(candidate.id.clone()).await.ok();
        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        outbound
            .register_device(
                candidate.id.clone(),
                candidate.kind.human_name(),
                ROW_COUNT as u8,
                COL_COUNT as u8,
                ENCODER_COUNT as u8,
                DEVICE_TYPE,
            )
            .await
            .ok();
    }

    log::info!("Device {} → SOFTWARE", candidate.id);
}

/// Handles events from device to OpenDeck
async fn device_events_task(candidate: &CandidateDevice) -> Result<(), MirajazzError> {
    log::info!("Connecting to {} for incoming events", candidate.id);

    let devices_lock = DEVICES.read().await;
    let reader = match devices_lock.get(&candidate.id) {
        Some(device) => device.get_reader(crate::inputs::process_input),
        None => return Ok(()),
    };
    drop(devices_lock);

    log::info!("Connected to {} for incoming events", candidate.id);

    log::info!("Reader is ready for {}", candidate.id);

    // --- Estado para el toggle por gesto ---
    // IDA a standalone: knob1-push (EncoderDown(0)) x3 en software.
    //   knob1-push es distinguible (encoder 0), así que knob2/knob3 no interfieren acá.
    // RETORNO a software: ráfaga de DEVCFG en standalone.
    //   En standalone knob1 y knob2 son INDISTINGUIBLES (mismo DEVCFG) y hay un heartbeat
    //   (~1/seg), por eso el retorno exige una ráfaga RÁPIDA y deliberada (giro brusco):
    //   muchos DEVCFG en una ventana muy corta, que la navegación normal de submenús no alcanza.
    use std::time::{Duration, Instant};
    const PUSH_TAPS: usize = 3; // pulsaciones de knob1 para ir a standalone
    const PUSH_WINDOW: Duration = Duration::from_millis(900);
    // ↓↓↓ AJUSTAR ESTOS DOS SI HACE FALTA ↓↓↓
    // - Si el giro brusco NO te devuelve: bajá DEVCFG_TAPS (p.ej. 4) o subí DEVCFG_WINDOW (p.ej. 600).
    // - Si navegar submenús te saca sin querer: subí DEVCFG_TAPS (p.ej. 7) o bajá DEVCFG_WINDOW (p.ej. 350).
    const DEVCFG_TAPS: usize = 5; // DEVCFG en ráfaga para volver a software
    const DEVCFG_WINDOW: Duration = Duration::from_millis(500);
    let mut push_taps: Vec<Instant> = Vec::new();
    let mut devcfg_taps: Vec<Instant> = Vec::new();

    loop {
        log::info!("Reading updates...");

        let updates = match reader.read(None).await {
            Ok(updates) => updates,
            Err(e) => {
                if !handle_error(&candidate.id, e).await {
                    break;
                }

                continue;
            }
        };

        let standalone = STANDALONE
            .read()
            .await
            .get(&candidate.id)
            .copied()
            .unwrap_or(false);

        for update in updates {
            log::info!("New update: {:#?}", update);

            let id = candidate.id.clone();

            // ---- Gesto: knob1-push x3 rápido => ir a standalone (menús nativos) ----
            // El press de knob1 SÍ se reenvía a OpenDeck (control usable); solo si se detecta el
            // triple-tap rápido se dispara el toggle y ESE press no se reenvía.
            if let DeviceStateUpdate::EncoderDown(0) = update {
                if !standalone {
                    let now = Instant::now();
                    push_taps.retain(|t| now.duration_since(*t) <= PUSH_WINDOW);
                    push_taps.push(now);
                    if push_taps.len() >= PUSH_TAPS {
                        push_taps.clear();
                        log::info!("Gesto knob1 x{} → STANDALONE", PUSH_TAPS);
                        go_standalone(&candidate.id).await;
                        continue; // el triple-tap va al toggle, no se reenvía
                    }
                    // si no completó el gesto, cae al reenvío normal de abajo (knob1 usable)
                }
            }

            // ---- Gesto: ráfaga de DEVCFG (giro brusco en standalone) => volver a software ----
            if let DeviceStateUpdate::DevCfg = update {
                if standalone {
                    let now = Instant::now();
                    devcfg_taps.retain(|t| now.duration_since(*t) <= DEVCFG_WINDOW);
                    devcfg_taps.push(now);
                    if devcfg_taps.len() >= DEVCFG_TAPS {
                        log::info!(
                            "Ráfaga DEVCFG x{} en {:?} → SOFTWARE",
                            devcfg_taps.len(),
                            DEVCFG_WINDOW
                        );
                        devcfg_taps.clear();
                        go_software(candidate).await;
                    }
                }
                continue; // DEVCFG nunca se reenvía a OpenDeck
            }

            // En standalone no reenviamos ningún otro evento (el firmware maneja todo)
            if standalone {
                continue;
            }

            if let Some(outbound) = OUTBOUND_EVENT_MANAGER.lock().await.as_mut() {
                match update {
                    DeviceStateUpdate::ButtonDown(key) => outbound.key_down(id, key).await.unwrap(),
                    DeviceStateUpdate::ButtonUp(key) => outbound.key_up(id, key).await.unwrap(),
                    DeviceStateUpdate::EncoderDown(encoder) => {
                        outbound.encoder_down(id, encoder).await.unwrap();
                    }
                    DeviceStateUpdate::EncoderUp(encoder) => {
                        outbound.encoder_up(id, encoder).await.unwrap();
                    }
                    DeviceStateUpdate::EncoderTwist(encoder, val) => {
                        outbound
                            .encoder_change(id, encoder, val as i16)
                            .await
                            .unwrap();
                    }
                    DeviceStateUpdate::DevCfg => {} // ya manejado arriba
                }
            }
        }
    }

    Ok(())
}

/// Handles different combinations of "set image" event, including clearing the specific buttons and whole device
/// Acumula la imagen de una tecla en el cache del device SIN hacer flush.
/// El flush (con un solo STP para todas las teclas) lo dispara el debounce en main.rs.
pub async fn handle_set_image_no_flush(
    device: &Device,
    evt: SetImageEvent,
) -> Result<(), MirajazzError> {
    match (evt.position, evt.image) {
        (Some(position), Some(image)) => {
            log::info!("Queueing image for button {}", position);

            // OpenDeck sends image as a data url, so parse it using a library
            let url = DataUrl::process(image.as_str()).unwrap();
            let (body, _fragment) = url.decode_to_vec().unwrap();

            // DUMP de la ENTRADA: el JPEG EXACTO que OpenDeck nos manda (antes de procesarlo).
            // Es la pieza que nunca capturamos (py_yahoo es el .png directo, no esto). Si
            // K1PRO_DUMP_DIR está seteada, lo guardamos como in_keyN.jpg para analizarlo.
            if let Ok(dir) = std::env::var("K1PRO_DUMP_DIR") {
                if !dir.trim().is_empty() {
                    let p = format!("{}/in_pos{}_{}.{}", dir.trim_end_matches('/'), position,
                        url.mime_type().subtype, "jpg");
                    let _ = std::fs::write(&p, &body);
                    log::info!("dump entrada: pos {} mime {} {} B -> {}", position, url.mime_type(), body.len(), p);
                }
            }

            if url.mime_type().subtype != "jpeg" {
                log::error!("Incorrect mime type: {}", url.mime_type());
                return Ok(());
            }

            let image = load_from_memory_with_format(body.as_slice(), image::ImageFormat::Jpeg)?;
            log::info!("OpenDeck img pos {}: {}x{}", position, image::GenericImageView::dimensions(&image).0, image::GenericImageView::dimensions(&image).1);
            let kind = Kind::from_vid_pid(device.vid, device.pid).unwrap();

            device
                .set_button_image(
                    opendeck_to_device(position),
                    get_image_format_for_key(&kind, position),
                    image,
                )
                .await?;
            // NO flush aquí: lo hace el debounce.
        }
        (Some(position), None) => {
            device
                .clear_button_image(opendeck_to_device(position))
                .await?;
            // El clear de una tecla suelta sí necesita verse; un flush puntual está bien.
            device.flush().await?;
        }
        (None, None) => {
            device.clear_all_button_images().await?;
            device.flush().await?;
        }
        _ => {}
    }

    Ok(())
}

#[allow(dead_code)]
pub async fn handle_set_image(device: &Device, evt: SetImageEvent) -> Result<(), MirajazzError> {
    match (evt.position, evt.image) {
        (Some(position), Some(image)) => {
            log::info!("Setting image for button {}", position);

            // OpenDeck sends image as a data url, so parse it using a library
            let url = DataUrl::process(image.as_str()).unwrap(); // Isn't expected to fail, so unwrap it is
            let (body, _fragment) = url.decode_to_vec().unwrap(); // Same here

            // Allow only image/jpeg mime for now
            if url.mime_type().subtype != "jpeg" {
                log::error!("Incorrect mime type: {}", url.mime_type());

                return Ok(()); // Not a fatal error, enough to just log it
            }

            let image = load_from_memory_with_format(body.as_slice(), image::ImageFormat::Jpeg)?;

            let kind = Kind::from_vid_pid(device.vid, device.pid).unwrap(); // Safe to unwrap here, because device is already filtered

            device
                .set_button_image(
                    opendeck_to_device(position),
                    get_image_format_for_key(&kind, position),
                    image,
                )
                .await?;
            device.flush().await?;
        }
        (Some(position), None) => {
            device
                .clear_button_image(opendeck_to_device(position))
                .await?;
            device.flush().await?;
        }
        (None, None) => {
            device.clear_all_button_images().await?;
            device.flush().await?;
        }
        _ => {}
    }

    Ok(())
}
