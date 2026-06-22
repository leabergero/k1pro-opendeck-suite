use mirajazz::{error::MirajazzError, types::DeviceInput};

use crate::mappings::{ENCODER_COUNT, KEY_COUNT};

// --- Mapeo grilla OpenDeck <-> numeración de teclas del device ---
// El K1 Pro NO numera las teclas en orden de grilla (fila por fila); las numera por
// columnas y espejado. Deducido del hardware (fotos de pantalla + test de pulsación):
//   tecla física (= pos OpenDeck deseada)  ->  código/key del device
//     sup-izq(0)=5  sup-centro(1)=3  sup-der(2)=1
//     inf-izq(3)=6  inf-centro(4)=4  inf-der(5)=2
// De ahí salen los dos mapeos (índices 0..5):
//   OpenDeck pos -> device index   (para ubicar la imagen en la tecla correcta)
const OPENDECK_TO_DEVICE: [u8; 6] = [4, 2, 0, 5, 3, 1];
//   device index -> OpenDeck pos   (para que al apretar dispare la acción correcta)
const DEVICE_TO_OPENDECK: [usize; 6] = [2, 5, 1, 4, 0, 3];

// --- Códigos de knob (confirmados por captura/--debug del K1 Pro) ---
// knob1: izq 0x50 / der 0x51 / pulsar 0x25
// knob2: izq 0x60 / der 0x61 / pulsar 0x30
// knob3: izq 0x90 / der 0x91 / pulsar 0x31
const K1_CCW: u8 = 0x50;
const K1_CW: u8 = 0x51;
const K1_PUSH: u8 = 0x25;
const K2_CCW: u8 = 0x60;
const K2_CW: u8 = 0x61;
const K2_PUSH: u8 = 0x30;
const K3_CCW: u8 = 0x90;
const K3_CW: u8 = 0x91;
const K3_PUSH: u8 = 0x31;

/// Procesa un evento crudo del device.
/// `input` = data[9] (tecla 1-6 o código de knob), `state` = data[10] (1=down, 0=up).
pub fn process_input(input: u8, state: u8) -> Result<DeviceInput, MirajazzError> {
    log::info!("Processing input: {:#04x}, {}", input, state);

    // Teclas físicas: 1..=KEY_COUNT
    if input >= 1 && (input as usize) <= KEY_COUNT {
        return read_button_press(input, state);
    }

    // Knobs: pulsación (state change) o giro (twist)
    match input {
        K1_PUSH => Ok(encoder_press(0, state)),
        K2_PUSH => Ok(encoder_press(1, state)),
        K3_PUSH => Ok(encoder_press(2, state)),

        K1_CW => Ok(encoder_twist(0, 1)),
        K1_CCW => Ok(encoder_twist(0, -1)),
        K2_CW => Ok(encoder_twist(1, 1)),
        K2_CCW => Ok(encoder_twist(1, -1)),
        K3_CW => Ok(encoder_twist(2, 1)),
        K3_CCW => Ok(encoder_twist(2, -1)),

        // Cualquier otra cosa (frames de status, etc.) se ignora silenciosamente
        _ => Err(MirajazzError::BadData),
    }
}

/// Estado de las 6 teclas como vector de bool (true = presionada)
fn read_button_states(pressed_index: usize, state: u8) -> Vec<bool> {
    let mut bools = vec![false; KEY_COUNT];
    if pressed_index < KEY_COUNT {
        bools[pressed_index] = state != 0;
    }
    bools
}

fn read_button_press(input: u8, state: u8) -> Result<DeviceInput, MirajazzError> {
    // input = código del device (1..6). Lo pasamos a índice de device (0..5) y de ahí
    // a la posición de OpenDeck, para que apretar una tecla dispare la acción correcta.
    let device_index = (input - 1) as usize;
    let od_pos = DEVICE_TO_OPENDECK[device_index];
    Ok(DeviceInput::ButtonStateChange(read_button_states(od_pos, state)))
}

/// Pulsación de encoder: vector de bool por encoder
fn encoder_press(index: usize, state: u8) -> DeviceInput {
    let mut bools = vec![false; ENCODER_COUNT];
    if index < ENCODER_COUNT {
        bools[index] = state != 0;
    }
    DeviceInput::EncoderStateChange(bools)
}

/// Giro de encoder: vector i8 por encoder con el delta (+1 der / -1 izq)
fn encoder_twist(index: usize, delta: i8) -> DeviceInput {
    let mut twist = vec![0i8; ENCODER_COUNT];
    if index < ENCODER_COUNT {
        twist[index] = delta;
    }
    DeviceInput::EncoderTwist(twist)
}

/// Mapeo de índice OpenDeck -> índice de tecla del device, para ubicar las imágenes.
/// (El device numera por columnas y espejado; ver OPENDECK_TO_DEVICE arriba.)
pub fn opendeck_to_device(key: u8) -> u8 {
    OPENDECK_TO_DEVICE[key as usize]
}
