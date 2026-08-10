use async_hid::{
    AsyncHidWrite, Device as HidDevice, DeviceId, DeviceInfo as HidDeviceInfo, DeviceReader,
    DeviceWriter, HidBackend,
};
use futures_lite::{Stream, StreamExt};
use image::DynamicImage;
use std::{
    collections::{HashMap, HashSet},
    convert::identity,
    str::{from_utf8, Utf8Error},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use tokio::sync::Mutex;

use std::sync::LazyLock;

use crate::{
    error::MirajazzError,
    images::convert_image_with_format,
    state::{DeviceState, DeviceStateReader},
    types::{DeviceInput, DeviceLifecycleEvent, ImageFormat},
};

/// Respiro (ms) entre chunks. Default 20 (protocol oficial v9). Ajustable sin recompilar: K1PRO_CHUNK_DELAY_MS.
static CHUNK_DELAY_MS: LazyLock<u64> = LazyLock::new(|| {
    std::env::var("K1PRO_CHUNK_DELAY_MS")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(20)
});

/// Respiro (ms) tras BAT, ANTES de chunks. Default 30 (protocol oficial v9). Ajustable: K1PRO_BAT_DELAY_MS.
static BAT_DELAY_MS: LazyLock<u64> = LazyLock::new(|| {
    std::env::var("K1PRO_BAT_DELAY_MS")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(30)
});

/// Respiro (ms) tras el STP de una imagen, antes del BAT de la siguiente (multi-tecla).
/// Históricamente este valor estaba en 1000 ms porque se creía que el firmware se
/// desincronizaba con imágenes distintas en ráfaga; la auditoría posterior (v9.0) determinó
/// que el corte real era el manejo de ALPHA mal hecho, no el gap (ver images.rs). Con el
/// alpha resuelto, 5 ms alcanza. Mantener este valor alto bloqueaba `tx_lock` por segundos
/// completos en cada flush multi-tecla, lo cual retrasaba CUALQUIER comando que comparta el
/// lock (incluidos los comandos RGB de crt_cmd) hasta 0.5-1 s. Ajustable: K1PRO_IMAGE_GAP_MS.
static IMAGE_GAP_MS: LazyLock<u64> = LazyLock::new(|| {
    std::env::var("K1PRO_IMAGE_GAP_MS")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(5)
});

/// Creates an instance of the async-hid backend
///
/// Can be used if you don't want to link async-hid crate into your project
pub fn new_hid_backend() -> HidBackend {
    HidBackend::default()
}

/// Struct for finding specific connected device
#[derive(Debug, Clone)]
pub struct DeviceQuery {
    usage_page: u16,
    usage_id: u16,
    vendor_id: u16,
    product_id: u16,
}

impl DeviceQuery {
    pub const fn new(usage_page: u16, usage_id: u16, vendor_id: u16, product_id: u16) -> Self {
        Self {
            usage_page,
            usage_id,
            vendor_id,
            product_id,
        }
    }
}

fn check_device(device: HidDevice, queries: &[DeviceQuery]) -> Option<HidDevice> {
    if !queries.iter().any(|query| {
        device.matches(
            query.usage_page,
            query.usage_id,
            query.vendor_id,
            query.product_id,
        )
    }) {
        return None;
    }

    Some(device)
}

/// Returns a list of devices as (Kind, Serial Number) that could be found using hid backend.
pub async fn list_devices(queries: &[DeviceQuery]) -> Result<HashSet<HidDevice>, MirajazzError> {
    let devices = HidBackend::default()
        .enumerate()
        .await?
        .filter_map(|d| check_device(d, queries))
        .collect::<HashSet<_>>()
        .await;

    Ok(devices)
}

pub struct DeviceWatcher {
    initialized: bool,
    id_map: Arc<Mutex<HashMap<DeviceId, HidDeviceInfo>>>,
    connected: Arc<Mutex<HashSet<HidDeviceInfo>>>,
}

impl DeviceWatcher {
    /// Builds new device watcher
    pub fn new() -> Self {
        Self {
            initialized: false,
            id_map: Arc::new(Mutex::new(HashMap::new())),
            connected: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    /// Returns [Stream] of device connect/disconnect events
    ///
    /// **NOTE:** Only watches new events, to get already connected devices, use [list_devices]
    ///
    /// **NOTE:** Can only be called once per instance of [DeviceWatcher]
    pub async fn watch<'a>(
        &'a mut self,
        queries: &'a [DeviceQuery],
    ) -> Result<impl Stream<Item = DeviceLifecycleEvent> + Send + Unpin + use<'a>, MirajazzError>
    {
        let backend = HidBackend::default();

        if self.initialized {
            return Err(MirajazzError::WatcherAlreadyInitialized);
        }

        self.initialized = true;

        // We need to fill the devices list beforehand, because we need to track disconnected devices
        let already_connected = HidBackend::default()
            .enumerate()
            .await?
            .filter_map(|d| Some((d.id.clone(), check_device(d, queries)?)))
            .collect::<HashSet<_>>()
            .await;

        let mut map = self.id_map.lock().await;
        let mut connected = self.connected.lock().await;

        for (id, device) in already_connected.into_iter() {
            map.insert(id, device.clone());
            connected.insert(device.clone());
        }

        drop(map);
        drop(connected);

        let watcher = backend
            .watch()?
            .then(|e| async {
                match e {
                    async_hid::DeviceEvent::Connected(device_id) => {
                        let device = HidBackend::default()
                            .query_devices(&device_id)
                            .await
                            .unwrap()
                            .filter_map(|d| check_device(d, queries))
                            .last()?;

                        let info = device.clone();
                        drop(device);

                        self.id_map.lock().await.insert(device_id, info.clone());
                        let new = self.connected.lock().await.insert(info.clone());

                        if new {
                            Some(DeviceLifecycleEvent::Connected(info))
                        } else {
                            None
                        }
                    }
                    async_hid::DeviceEvent::Disconnected(device_id) => {
                        let info = self.id_map.lock().await.remove(&device_id)?;
                        let existed = self.connected.lock().await.remove(&info);

                        if existed {
                            Some(DeviceLifecycleEvent::Disconnected(info))
                        } else {
                            None
                        }
                    }
                }
            })
            .filter_map(identity);

        Ok(Box::pin(watcher))
    }
}

/// Extracts string from byte array, removing \0 symbols
pub fn extract_str(bytes: &[u8]) -> Result<String, Utf8Error> {
    Ok(from_utf8(bytes)?.replace('\0', "").to_string())
}

struct ImageCache {
    key: u8,
    image_data: Vec<u8>,
}

/// Interface for a device
pub struct Device {
    /// Vendor ID of the device
    pub vid: u16,
    /// Product ID of the device
    pub pid: u16,
    /// Serial number
    pub serial_number: String,
    /// Protocol version
    protocol_version: usize,
    /// Number of keys
    key_count: usize,
    /// Number of encoders
    encoder_count: usize,
    /// Packet size
    packet_size: usize,
    /// Device reader
    reader: Arc<Mutex<DeviceReader>>,
    /// Device writer (solo se usa en no-Linux; en Linux escribimos por el fd bloqueante)
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    writer: Arc<Mutex<DeviceWriter>>,
    /// Temporarily cache the image before sending it to the device
    image_cache: Mutex<Vec<ImageCache>>,
    /// Serializa operaciones COMPLETAS (flush de imagen vs keepalive) para que el CONNECT
    /// del keepalive no se intercale entre el BAT, los chunks y el STP de una imagen.
    /// async-hid toma/suelta su lock por cada report; sin esto, el keepalive se cuela en
    /// medio del stream de imagen y el firmware lo decodifica mal (glitch en el plugin,
    /// aunque el mismo JPEG sale perfecto enviado de corrido).
    tx_lock: Mutex<()>,
    /// Device needs to be initialized
    initialized: AtomicBool,
    /// (Linux) Descriptor BLOQUEANTE a /dev/hidraw para escribir las imágenes igual que el
    /// script de pruebas (os.write bloqueante), que nunca glitchea. async-hid escribe de
    /// forma no-bloqueante y fragmenta/desincroniza el stream de imagen en el firmware
    /// (el mismo JPEG sale perfecto por el script y con glitch por el plugin). Lazy: se
    /// abre en el primer write. Si no se puede, se cae al writer async-hid.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    blocking_fd: Mutex<Option<std::fs::File>>,
}

/// Static functions of the struct
impl Device {
    /// Attempts to connect to the device
    pub async fn connect(
        dev: &HidDeviceInfo,
        protocol_version: usize,
        key_count: usize,
        encoder_count: usize,
    ) -> Result<Device, MirajazzError> {
        assert!(
            protocol_version != 0,
            "Use protocol_version 1 instead of 0. Protocol version 0 will be set automatically when needed"
        );

        assert!(
            protocol_version <= 3,
            "Maximum supported protocol version is 3"
        );

        let device = HidBackend::default().query_devices(&dev.id).await?.last();

        let device = match device {
            Some(device) => device,
            None => return Err(MirajazzError::DeviceNotFoundError),
        };

        let serial_number = match (device.serial_number.clone(), protocol_version) {
            // There is pv 1 devices that don't have serial number *at all*
            //
            // Because 355499441494 is a hardcoded serial for pv 1 devices,
            // and Windows also fucks up the serial number for these devices,
            // just hardcode it on our side ¯\_(ツ)_/¯
            (_, 1) => "355499441494".to_string(),

            // Everything with pv 2 and greater should have serial
            (Some(serial), _) => serial,

            // If there is some pv 2+ device without serial number, return an error
            (None, _) => return Err(MirajazzError::InvalidDeviceError),
        };

        let (reader, writer) = device.open().await?;

        // If device is missing serial number, it's probably firmware `1.0.0.0`
        // In this case, set protocol version to 0
        //
        // This protocol version can only be set automatically
        let override_protocol_version = if device.serial_number.is_none() {
            0
        } else {
            protocol_version // Otherwise, keep provided protocol version
        };

        Ok(Device {
            vid: device.vendor_id,
            pid: device.product_id,
            serial_number,
            protocol_version: override_protocol_version,
            key_count,
            encoder_count,
            reader: Arc::new(Mutex::new(reader)),
            writer: Arc::new(Mutex::new(writer)),
            packet_size: if protocol_version >= 2 { 1023 } else { 512 },
            image_cache: Mutex::new(vec![]),
            tx_lock: Mutex::new(()),
            initialized: false.into(),
            blocking_fd: Mutex::new(None),
        })
    }
}

/// Instance methods of the struct
impl Device {
    /// Returns key count
    pub fn key_count(&self) -> usize {
        self.key_count
    }

    /// Returns encoder count
    pub fn encoder_count(&self) -> usize {
        self.encoder_count
    }

    /// Returns serial number of the device
    pub fn serial_number(&self) -> &String {
        &self.serial_number
    }

    /// Initializes the device
    async fn initialize(&self) -> Result<(), MirajazzError> {
        if self.initialized.load(Ordering::Acquire) {
            return Ok(());
        }

        self.initialized.store(true, Ordering::Release);

        let mut buf = vec![0x04, 0x43, 0x52, 0x54, 0x00, 0x00, 0x44, 0x49, 0x53];
        self.write_extended_data(&mut buf).await?;

        let mut buf = vec![
            0x04, 0x43, 0x52, 0x54, 0x00, 0x00, 0x4c, 0x49, 0x47, 0x00, 0x00, 0x00, 0x00,
        ];
        self.write_extended_data(&mut buf).await?;

        Ok(())
    }

    /// Resets the device
    pub async fn reset(&self) -> Result<(), MirajazzError> {
        self.initialize().await?;

        self.set_brightness(100).await?;
        self.clear_all_button_images().await?;

        Ok(())
    }

    /// Sets brightness of the device, value range is 0 - 100
    pub async fn set_brightness(&self, percent: u8) -> Result<(), MirajazzError> {
        self.initialize().await?;

        let percent = percent.clamp(0, 100);

        let mut buf = vec![
            0x04, 0x43, 0x52, 0x54, 0x00, 0x00, 0x4c, 0x49, 0x47, 0x00, 0x00, percent,
        ];

        self.write_extended_data(&mut buf).await?;

        Ok(())
    }

    /// Helper: arma y envía un comando CRT (`04 43 52 54 00 00` + opcode + params), relleno a
    /// 1025. Los comandos de control (RGB/luz) van por este camino, bloqueante, igual que las
    /// imágenes. Toma tx_lock para que no se intercale en medio de un envío de imagen ni del
    /// keepalive (el firmware se desincroniza si un comando se cuela entre BAT y STP).
    async fn crt_cmd(&self, op: &[u8], params: &[u8]) -> Result<(), MirajazzError> {
        self.initialize().await?;
        let _tx = self.tx_lock.lock().await;
        let mut buf: Vec<u8> = vec![0x04, 0x43, 0x52, 0x54, 0x00, 0x00];
        buf.extend_from_slice(op);
        buf.extend_from_slice(params);
        self.write_extended_data(&mut buf).await
    }

    // ---- Anillo RGB del teclado (comandos del configurador oficial VSD) ----
    // Extraídos del source map oficial (stores/device.js, components/lightEffect.vue). COLOR
    // está respaldado por el handshake que funciona; LLUM/LMOD/LSPD/BASECO son fiables pero
    // conviene validarlos en hardware con el banco de pruebas (k1pro-test rgb-*).

    /// Brillo del anillo RGB (LLUM 00 + nivel 0..100).
    pub async fn set_ring_brightness(&self, level: u8) -> Result<(), MirajazzError> {
        self.crt_cmd(b"LLUM", &[0x00, level.min(100)]).await
    }

    /// Efecto de luz (LMOD + modo 0..15). TABLA REAL (del configurador oficial, verificada en
    /// hardware — la del i18n estaba mal): 0=estático 1=gradiente 2=respiración 3=onda
    /// 4=onda arriba-abajo 5=molino 6=fuente colorida 7=fuegos 8=banda(diagonal) 9=pixel
    /// 10=al toque 11=halo 12=torrente 13=grilla 14=ripple 15=juego. Se precede de RGBS.
    pub async fn set_ring_effect(&self, mode: u8) -> Result<(), MirajazzError> {
        self.crt_cmd(b"RGBS", &[]).await?;
        self.crt_cmd(b"LMOD", &[0x00, mode.min(15)]).await
    }

    /// Velocidad del efecto (LSPD 00 + velocidad).
    pub async fn set_ring_speed(&self, speed: u8) -> Result<(), MirajazzError> {
        self.crt_cmd(b"LSPD", &[0x00, speed]).await
    }

    /// Color del anillo (COLOR): color propio (monocromo), switchValue=0x01.
    pub async fn set_ring_color(&self, r: u8, g: u8, b: u8) -> Result<(), MirajazzError> {
        self.set_ring_color_sw(0x01, r, g, b).await
    }

    /// COLOR con switchValue explícito. `sw=0x00` = paleta MULTICOLOR del firmware (rainbow:
    /// los efectos usan su arcoíris interno), `sw=0x01` = color propio (monocromo). Confirmado
    /// en hardware: el mismo LMOD se ve rainbow con sw=0 y de un color con sw=1.
    pub async fn set_ring_color_sw(
        &self,
        sw: u8,
        r: u8,
        g: u8,
        b: u8,
    ) -> Result<(), MirajazzError> {
        let (h, s, v) = rgb_to_hsv(r, g, b);
        let s_byte = ((s as u16 * 255) / 100) as u8;
        let v_byte = ((v as u16 * 255) / 100) as u8;
        self.crt_cmd(b"RGBS", &[]).await?;
        self.crt_cmd(
            b"COLOR",
            &[sw, r, g, b, (h >> 8) as u8, (h & 0xff) as u8, s_byte, v_byte],
        )
        .await
    }

    /// Color de FONDO del anillo (BASECO = sendHs(hue, sat)): hue 16-bit big-endian + sat
    /// mapeada a 0..255. Es el "color de fondo" (2º picker); se ve con efectos que lo usan.
    pub async fn set_ring_base(&self, r: u8, g: u8, b: u8) -> Result<(), MirajazzError> {
        let (h, s, _v) = rgb_to_hsv(r, g, b);
        let sat_byte = ((s as u16 * 255) / 100) as u8;
        self.crt_cmd(b"BASECO", &[(h >> 8) as u8, (h & 0xff) as u8, sat_byte])
            .await
    }

    /// Writes raw image data to the device, not to be used directly
    async fn send_image(&self, key: u8, image_data: &[u8]) -> Result<(), MirajazzError> {

        // El firmware V3 (K1 Pro) espera la longitud SIN los 2 bytes del marcador EOI (ff d9),
        // aunque igual hay que enviar el JPEG completo. (Confirmado por captura USB.)
        let declared_len = if image_data.len() >= 2 && image_data[image_data.len() - 2..] == [0xff, 0xd9] {
            image_data.len() - 2
        } else {
            image_data.len()
        };

        let mut buf = vec![
            0x04, // report-id 0x04 (el device lo declara en su HID descriptor)
            0x43,
            0x52,
            0x54,
            0x00,
            0x00,
            0x42,
            0x41,
            0x54,
            0x00,
            0x00,
            (declared_len >> 8) as u8,
            declared_len as u8,
            key + 1,
        ];

        self.write_extended_data(&mut buf).await?;

        // Delay de 30ms tras BAT, ANTES de chunks (protocol oficial v9)
        tokio::time::sleep(std::time::Duration::from_millis(*BAT_DELAY_MS)).await;

        self.write_image_data_reports(image_data).await?;

        // STP por imagen: cada tecla se commitea individualmente, igual que cmd_grid del
        // script de oro (que funciona en multi-tecla). El "1 STP final" para todas las teclas
        // desincronizaba el firmware y salían cortadas.
        let mut stp = vec![0x04, 0x43, 0x52, 0x54, 0x00, 0x00, 0x53, 0x54, 0x50];
        self.write_extended_data(&mut stp).await?;

        Ok(())
    }

    /// Writes image data to device, changes must be flushed with [Device::flush] before
    /// they will appear on the device!
    pub async fn write_image(&self, key: u8, image_data: &[u8]) -> Result<(), MirajazzError> {
        let mut cache = self.image_cache.lock().await;
        // Si ya hay una imagen pendiente para esta tecla, la REEMPLAZAMOS (nos quedamos con la
        // última) en vez de acumular duplicados. OpenDeck puede mandar set_image varias veces
        // para la misma tecla; sin esto el flush mandaba la misma tecla N veces seguidas con
        // BAT+STP cada una, desincronizando el firmware (glitch).
        if let Some(entry) = cache.iter_mut().find(|e| e.key == key) {
            entry.image_data = image_data.to_vec();
        } else {
            cache.push(ImageCache {
                key,
                image_data: image_data.to_vec(),
            });
        }

        Ok(())
    }

    /// Sets button's image to blank, changes must be flushed with [Device::flush] before
    /// they will appear on the device!
    pub async fn clear_button_image(&self, key: u8) -> Result<(), MirajazzError> {
        self.initialize().await?;
        // Sacarla del cache persistente: si no, el round-robin de flush() la seguiría
        // reenviando para siempre (el cache ya NO se vacía solo en cada flush, ver flush()).
        self.image_cache.lock().await.retain(|e| e.key != key);
        // tx_lock para que el CLE no se cuele en medio de un envío de imagen ni del keepalive.
        let _tx = self.tx_lock.lock().await;
        self.clear_button_image_nolock(key).await
    }

    /// Manda el CLE sin tomar tx_lock (el llamador debe tenerlo). Evita doble-lock cuando
    /// clear_all_button_images encadena varios clears.
    async fn clear_button_image_nolock(&self, key: u8) -> Result<(), MirajazzError> {
        let mut buf = vec![
            0x04, // report-id correcto (la app usa 0x04; antes 0x00 = el firmware lo ignoraba).
            0x43,
            0x52,
            0x54,
            0x00,
            0x00,
            0x43,
            0x4c,
            0x45,
            0x00,
            0x00,
            0x00,
            if key == 0xff { 0xff } else { key + 1 },
        ];

        self.write_extended_data(&mut buf).await?;

        Ok(())
    }

    /// Sets blank images to every button, changes must be flushed with [Device::flush] before
    /// they will appear on the device!
    pub async fn clear_all_button_images(&self) -> Result<(), MirajazzError> {
        self.initialize().await?;

        // Vaciar el cache persistente: ver comentario en clear_button_image.
        self.image_cache.lock().await.clear();

        // tx_lock una sola vez para todo el clear-all (CLE 0xFF + STP), atómico vs imagen/keepalive.
        let _tx = self.tx_lock.lock().await;

        self.clear_button_image_nolock(0xFF).await?;

        if self.protocol_version >= 2 {
            // Protocol v2/v3 requires STP to commit clearing the screen
            let mut buf = vec![0x04, 0x43, 0x52, 0x54, 0x00, 0x00, 0x53, 0x54, 0x50];

            self.write_extended_data(&mut buf).await?;
        }

        Ok(())
    }

    /// Sets specified button's image, changes must be flushed with [Device::flush] before
    /// they will appear on the device!
    pub async fn set_button_image(
        &self,
        key: u8,
        image_format: ImageFormat,
        image: DynamicImage,
    ) -> Result<(), MirajazzError> {
        self.initialize().await?;

        let image_data = convert_image_with_format(image_format, image).await?;

        self.write_image(key, &image_data).await?;

        Ok(())
    }

    /// Puts device to sleep
    pub async fn sleep(&self) -> Result<(), MirajazzError> {
        self.initialize().await?;

        let mut buf = vec![0x04, 0x43, 0x52, 0x54, 0x00, 0x00, 0x48, 0x41, 0x4e];
        self.write_extended_data(&mut buf).await?;

        Ok(())
    }

    /// Make periodic events to the device, to keep it alive
    pub async fn keep_alive(&self) -> Result<(), MirajazzError> {
        self.initialize().await?;

        // Mismo tx_lock que flush: si hay un envío de imagen en curso, el CONNECT espera
        // a que termine en vez de intercalarse en medio del stream (causa del glitch).
        let _tx = self.tx_lock.lock().await;

        let mut buf = vec![
            0x04, 0x43, 0x52, 0x54, 0x00, 0x00, 0x43, 0x4F, 0x4E, 0x4E, 0x45, 0x43, 0x54,
        ];

        self.write_extended_data(&mut buf).await?;

        Ok(())
    }

    /// Shutdown the device
    pub async fn shutdown(&self) -> Result<(), MirajazzError> {
        self.initialize().await?;

        let mut buf = vec![
            0x04, 0x43, 0x52, 0x54, 0x00, 0x00, 0x43, 0x4c, 0x45, 0x00, 0x00, 0x44, 0x43,
        ];
        self.write_extended_data(&mut buf).await?;

        let mut buf = vec![0x04, 0x43, 0x52, 0x54, 0x00, 0x00, 0x48, 0x41, 0x4E];
        self.write_extended_data(&mut buf).await?;

        Ok(())
    }

    /// Flushes written images, updating displays
    pub async fn flush(&self) -> Result<(), MirajazzError> {
        self.initialize().await?;

        // REVERTIDO (v9.4): v9.3 probó NO vaciar el cache (round-robin de todas las teclas en
        // cada flush) pensando que el firmware lo necesitaba para animar GIFs. Resultado en
        // hardware: regresión de 10-15 s en cualquier actualización de imagen (reenviaba hasta
        // 6 imágenes en cascada por cada cambio), y el problema de los GIFs NO se resolvió. La
        // causa real de los GIFs sin animar resultó ser que OpenDeck no los anima como icono
        // estático (ver V9_AUDIT_Y_FIXES.md, sección v9.4) — no era un problema de round-robin
        // a nivel de protocolo. Se vuelve a vaciar el cache en cada flush: cada actualización
        // manda solo lo que cambió, rápido, como en v9.2.
        let images: Vec<ImageCache> = {
            let mut cache = self.image_cache.lock().await;
            if cache.is_empty() {
                return Ok(());
            }
            std::mem::take(&mut *cache)
        };

        // tx_lock toda la tanda para que el keepalive no intercale un CONNECT en medio.
        let _tx = self.tx_lock.lock().await;

        // Cada imagen se manda completa con su PROPIO STP (dentro de send_image). El respiro
        // tras cada chunk (CHUNK_DELAY_MS) va antes del STP. Entre imágenes se deja IMAGE_GAP_MS
        // (mínimo, 5 ms): el corte NO era el gap sino el alpha, así que un respiro chico alcanza.
        // NO hay un STP final único (ese patrón, el de v8.1, desincronizaba el firmware).
        let last = images.len().saturating_sub(1);
        for (i, image) in images.iter().enumerate() {
            // DUMP de diagnóstico: si K1PRO_DUMP_DIR está seteada, guarda el JPEG EXACTO que el
            // plugin va a mandar a cada tecla. Sirve para mandarlo por `k1pro-test rawgrid` y
            // separar si un glitch es del ENCODE (el JPEG sale mal) o del ENVÍO (el JPEG está
            // bien pero el plugin lo manda mal). Es el mismo método que cerró el caso del test.
            if let Ok(dir) = std::env::var("K1PRO_DUMP_DIR") {
                if !dir.trim().is_empty() {
                    let path = format!("{}/k1pro_key{}.jpg", dir.trim_end_matches('/'), image.key);
                    if let Err(e) = std::fs::write(&path, &image.image_data) {
                        eprintln!("dump: no pude escribir {path}: {e}");
                    } else {
                        eprintln!("dump: key {} -> {} ({} B)", image.key, path, image.image_data.len());
                    }
                }
            }
            self.send_image(image.key, &image.image_data).await?;
            if i < last && *IMAGE_GAP_MS > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(*IMAGE_GAP_MS)).await;
            }
        }

        Ok(())
    }

    /// Returns button state reader for this device
    ///
    /// Accepts function pointer for a function that maps raw device inputs to [DeviceInput]
    pub fn get_reader(
        &self,
        process_input: fn(u8, u8) -> Result<DeviceInput, MirajazzError>,
    ) -> Arc<DeviceStateReader> {
        #[allow(clippy::arc_with_non_send_sync)]
        Arc::new(DeviceStateReader {
            protocol_version: self.protocol_version,
            reader: self.reader.clone(),
            states: Mutex::new(DeviceState {
                buttons: vec![false; self.key_count],
                encoders: vec![false; self.encoder_count],
            }),
            process_input,
        })
    }

    /// Splits image data into chunks and writes them separately, not to be used directly
    async fn write_image_data_reports(&self, image_data: &[u8]) -> Result<(), MirajazzError> {
        let image_report_length = self.packet_size + 1;
        let image_report_header_length = 1;
        let image_report_payload_length = image_report_length - image_report_header_length;

        let mut page_number = 0;
        let mut bytes_remaining = image_data.len();

        let mut buf: Vec<u8> = Vec::with_capacity(image_report_length);
        while bytes_remaining > 0 {
            let this_length = bytes_remaining.min(image_report_payload_length);
            let bytes_sent = page_number * image_report_payload_length;

            // Header
            buf.clear();
            buf.push(0x04);
            buf.extend(&image_data[bytes_sent..bytes_sent + this_length]);

            // Adding padding
            buf.resize(image_report_length, 0);

            self.write_data(&buf).await?;

            bytes_remaining -= this_length;
            page_number += 1;

            // Respiro tras CADA chunk, INCLUIDO el último (antes del STP que manda send_image),
            // igual que el script de oro (cmd_single/cmd_grid). Sin esto el STP llega pegado al
            // último chunk y en multi-tecla el firmware corta TODAS las imágenes. Default 2 ms,
            // configurable con K1PRO_CHUNK_DELAY_MS.
            tokio::time::sleep(std::time::Duration::from_millis(*CHUNK_DELAY_MS)).await;
        }

        Ok(())
    }

    /// Writes data to device.
    ///
    /// En Linux escribe SIEMPRE con un descriptor BLOQUEANTE directo a /dev/hidraw (igual que el
    /// banco de pruebas, que nunca glitchea). **NO** hay fallback a async-hid: su
    /// `write_output_report` ignora los writes PARCIALES en release (`debug_assert_eq!` es no-op),
    /// y un report truncado/desalineado produce justo el síntoma "glitch + desfase vertical".
    /// Por eso, si no se puede abrir el hidraw bloqueante, fallamos fuerte (no escribimos mal).
    ///
    /// El `write()` real corre en `spawn_blocking` con timeout, y el Mutex async se suelta ANTES
    /// de esa llamada (solo protege abrir/clonar el fd). Motivo: si el USB se cuelga a mitad de
    /// una escritura, un `write()` bloqueante sin timeout dentro de un `tokio::sync::Mutex` deja
    /// ese hilo Y el mutex tomados para siempre — cualquier otra escritura futura (siguiente
    /// imagen, keepalive) queda esperando ese lock indefinidamente, y el plugin entero deja de
    /// responder (perillas, animaciones) hasta desenchufar físicamente el dispositivo. Con el
    /// timeout, si el `write()` no vuelve en 5s invalidamos el fd y seguimos — el hilo bloqueado
    /// queda huérfano en el pool de `spawn_blocking` (que tiene cientos de slots), pero el resto
    /// del plugin sigue vivo y el próximo intento abre un fd nuevo.
    pub async fn write_data(&self, payload: &[u8]) -> Result<(), MirajazzError> {
        #[cfg(target_os = "linux")]
        {
            use std::io::Write;

            let mut dup = {
                let mut guard = self.blocking_fd.lock().await;
                if guard.is_none() {
                    let path = find_vendor_hidraw(self.vid, self.pid).ok_or_else(|| {
                        eprintln!("write_data: no encontré el hidraw del device (5548:1025). ¿udev?");
                        MirajazzError::DeviceNotFoundError
                    })?;
                    let f = std::fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(&path)
                        .map_err(|e| {
                            eprintln!("write_data: no pude abrir {path} en O_RDWR ({e}). ¿permisos/udev?");
                            MirajazzError::DeviceNotFoundError
                        })?;
                    eprintln!("write_data: escritura BLOQUEANTE O_RDWR via {path}");
                    *guard = Some(f);
                }
                // dup(2) del fd: mismo archivo abierto, pero así soltamos el Mutex async antes
                // de bloquear un hilo real con el write().
                guard.as_ref().unwrap().try_clone().map_err(|e| {
                    eprintln!("write_data: no pude duplicar el fd ({e})");
                    MirajazzError::DeviceNotFoundError
                })?
            };

            let payload_owned = payload.to_vec();
            let payload_len = payload_owned.len();
            let write_result = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                tokio::task::spawn_blocking(move || dup.write(&payload_owned)),
            )
            .await;

            match write_result {
                // UN solo write() verificado. Un report HID NO se puede partir entre writes, así
                // que un write parcial es irrecuperable: lo avisamos pero no reintentamos
                // (reintentar mandaría un report nuevo y desincronizaría).
                Ok(Ok(Ok(n))) if n == payload_len => Ok(()),
                Ok(Ok(Ok(n))) => {
                    eprintln!("write_data: PARCIAL {n}/{payload_len} (irrecuperable, no se reintenta)");
                    Ok(())
                }
                Ok(Ok(Err(e))) => {
                    eprintln!("write_data: error de escritura ({e}); reabro el fd la próxima");
                    *self.blocking_fd.lock().await = None;
                    Ok(())
                }
                Ok(Err(join_err)) => {
                    eprintln!("write_data: la tarea de escritura falló ({join_err}); reabro el fd la próxima");
                    *self.blocking_fd.lock().await = None;
                    Ok(())
                }
                Err(_elapsed) => {
                    eprintln!(
                        "write_data: TIMEOUT de 5s escribiendo al device (¿USB colgado?); reabro el fd la próxima en vez de quedar trabado"
                    );
                    *self.blocking_fd.lock().await = None;
                    Ok(())
                }
            }
        }
        // En no-Linux no tenemos hidraw directo; usamos async-hid (sin garantía anti-parcial).
        #[cfg(not(target_os = "linux"))]
        {
            Ok(self.writer.lock().await.write_output_report(payload).await?)
        }
    }

    /// Writes data to device extending payload to the required size
    pub async fn write_extended_data(&self, payload: &mut Vec<u8>) -> Result<(), MirajazzError> {
        payload.resize(1 + self.packet_size, 0);

        self.write_data(payload).await
    }

    /// Set the device mode, for some devices it's required to set the device to the correct mode before sending any other command
    pub async fn set_mode(&self, mode: u8) -> Result<(), MirajazzError> {
        let mut buf = vec![
            0x04, // corregido: era 0x00 (report-id equivocado)
            0x43,
            0x52,
            0x54,
            0x00,
            0x00,
            0x4D,
            0x4F,
            0x44,
            0x00,
            0x00,
            0x30 + mode,
        ];
        self.write_extended_data(&mut buf).await
    }
}

/// RGB (0-255) -> (hue 0-359, sat 0-100, val 0-100). HSV estándar. Lo usa el anillo RGB:
/// el firmware oficial manda RGB y HSV juntos en el comando COLOR.
fn rgb_to_hsv(r: u8, g: u8, b: u8) -> (u16, u8, u8) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let d = max - min;
    let mut h = if d == 0.0 {
        0.0
    } else if max == rf {
        60.0 * (((gf - bf) / d).rem_euclid(6.0))
    } else if max == gf {
        60.0 * ((bf - rf) / d + 2.0)
    } else {
        60.0 * ((rf - gf) / d + 4.0)
    };
    if h < 0.0 {
        h += 360.0;
    }
    let s = if max == 0.0 { 0.0 } else { d / max };
    ((h as u16) % 360, (s * 100.0).round() as u8, (max * 100.0).round() as u8)
}

/// (Linux) `true` si el report_descriptor de ese hidraw declara el Report ID 0x04
/// (secuencia de items HID `0x85 0x04`). Es el canal de imágenes/RGB (comandos CRT). Es el
/// MISMO criterio que usa el configurador WebHID oficial (elige la collection cuyo report
/// tiene reportId === 4) y el banco de pruebas Rust: robusto entre reinicios/reenchufes,
/// a diferencia de la heurística frágil "input1 / última alfabética".
#[cfg(target_os = "linux")]
fn descriptor_has_report_id_4(hidraw_name: &str) -> bool {
    let path = format!("/sys/class/hidraw/{}/device/report_descriptor", hidraw_name);
    match std::fs::read(&path) {
        Ok(bytes) => bytes.windows(2).any(|w| w[0] == 0x85 && w[1] == 0x04),
        Err(_) => false,
    }
}

/// (Linux) Encuentra el /dev/hidraw de la interfaz vendor del device (la que recibe los
/// comandos CRT/imágenes). Se puede forzar manualmente con la variable de entorno K1PRO_HIDRAW.
/// Criterio de selección (en orden):
///   1) K1PRO_HIDRAW si está seteada.
///   2) el hidraw del device cuyo report_descriptor declara el **Report ID 0x04** (canal CRT).
///   3) fallback: HID_PHYS terminado en "input1".
///   4) fallback: la última por orden alfabético (hidraw5 antes que hidraw4).
#[cfg(target_os = "linux")]
fn find_vendor_hidraw(vid: u16, pid: u16) -> Option<String> {
    // Override manual: K1PRO_HIDRAW=/dev/hidrawN
    if let Ok(p) = std::env::var("K1PRO_HIDRAW") {
        if !p.trim().is_empty() {
            return Some(p.trim().to_string());
        }
    }
    let want_vid = format!("{:08X}", vid); // 0x5548 -> "00005548"
    let want_pid = format!("{:08X}", pid); // 0x1025 -> "00001025"
    let mut nodes: Vec<String> = std::fs::read_dir("/sys/class/hidraw")
        .ok()?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    nodes.sort();
    // (/dev/hidrawN, nombre, HID_PHYS, tiene_report_id_4)
    let mut matches: Vec<(String, String, String, bool)> = Vec::new();
    for dev in &nodes {
        let uevent = match std::fs::read_to_string(format!(
            "/sys/class/hidraw/{}/device/uevent",
            dev
        )) {
            Ok(s) => s,
            Err(_) => continue,
        };
        let up = uevent.to_uppercase();
        if up.contains(&want_vid) && up.contains(&want_pid) {
            let phys = uevent
                .lines()
                .find_map(|l| l.strip_prefix("HID_PHYS="))
                .unwrap_or("")
                .trim()
                .to_string();
            let rid4 = descriptor_has_report_id_4(dev);
            matches.push((format!("/dev/{}", dev), dev.clone(), phys, rid4));
        }
    }
    if matches.is_empty() {
        return None;
    }
    // 2) criterio principal: el que declara Report ID 0x04 en el descriptor.
    if let Some((node, _, _, _)) = matches.iter().find(|(_, _, _, rid4)| *rid4) {
        return Some(node.clone());
    }
    // 3) fallback: HID_PHYS que termina en "input1".
    if let Some((node, _, _, _)) = matches
        .iter()
        .find(|(_, _, phys, _)| phys.trim_end_matches('/').ends_with("input1"))
    {
        return Some(node.clone());
    }
    // 4) fallback: la última alfabética (hidraw5 antes que hidraw4).
    matches.last().map(|(n, _, _, _)| n.clone())
}
