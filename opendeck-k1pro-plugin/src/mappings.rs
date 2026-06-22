use mirajazz::{
    device::DeviceQuery,
    types::{HidDeviceInfo, ImageFormat, ImageMirroring, ImageMode, ImageRotation},
};

// Namespace único de 2 caracteres, debe coincidir con `DeviceNamespace` en manifest.json
pub const DEVICE_NAMESPACE: &str = "K1";

// Layout físico del Stream Dock K1 Pro: 2 filas x 3 columnas = 6 teclas LCD + 3 knobs
pub const ROW_COUNT: usize = 2;
pub const COL_COUNT: usize = 3;
pub const KEY_COUNT: usize = ROW_COUNT * COL_COUNT; // 6
pub const ENCODER_COUNT: usize = 3;

/// Tipo de dispositivo que se le declara a OpenDeck en `register_device`. El protocolo
/// (heredado del SDK de Elgato) usa 7 = Stream Deck Plus, que es el modelo con knobs/dials
/// que soportan PULSACIÓN además de giro. Con tipo 0 (Stream Deck normal, sin dials)
/// OpenDeck no ofrece la opción de asignar una acción a la pulsación del knob en su UI,
/// aunque el plugin reenvíe el evento de press igual. Confirmado contra el plugin
/// opendeck-akp05 (otro dispositivo Mirabox con knobs), que ya usa este mismo valor.
pub const DEVICE_TYPE: u8 = 7;

#[derive(Debug, Clone)]
pub enum Kind {
    K1Pro,
}

pub const MIRABOX_VID: u16 = 0x5548;
pub const K1PRO_PID: u16 = 0x1025;

// usage page 65440 (0xFFA0) y usage id 1
pub const K1PRO_QUERY: DeviceQuery = DeviceQuery::new(65440, 1, MIRABOX_VID, K1PRO_PID);

pub const QUERIES: [DeviceQuery; 1] = [K1PRO_QUERY];

/// Formato de imagen del K1 Pro: JPEG 64x64. La pantalla mostraba todo rotado 180°
/// respecto a lo correcto con Rot270, así que usamos Rot90 (= Rot270 + 180°).
pub fn get_image_format_for_key(_kind: &Kind, _key: u8) -> ImageFormat {
    ImageFormat {
        mode: ImageMode::JPEG,
        size: (64, 64),
        rotation: ImageRotation::Rot90,
        mirror: ImageMirroring::None,
    }
}

impl Kind {
    pub fn from_vid_pid(vid: u16, pid: u16) -> Option<Self> {
        match (vid, pid) {
            (MIRABOX_VID, K1PRO_PID) => Some(Kind::K1Pro),
            _ => None,
        }
    }

    /// El firmware V3 usa el protocolo "CRT" (protocol 3 en mirajazz)
    pub fn protocol_version(&self) -> usize {
        match self {
            Self::K1Pro => 3,
        }
    }

    pub fn human_name(&self) -> String {
        match &self {
            Self::K1Pro => "Stream Dock K1 Pro",
        }
        .to_string()
    }

    pub fn id_suffix(&self) -> String {
        match &self {
            Self::K1Pro => unreachable!(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct CandidateDevice {
    pub id: String,
    pub dev: HidDeviceInfo,
    pub kind: Kind,
}
