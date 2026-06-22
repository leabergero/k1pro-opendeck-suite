use async_hid::{AsyncHidRead, DeviceReader};
use futures_lite::FutureExt;
use std::{iter::zip, sync::Arc, time::Duration};
use tokio::{sync::Mutex, time};

use crate::{error::MirajazzError, types::DeviceInput};

/// Tells what changed in button states
#[derive(Copy, Clone, Debug, Hash)]
pub enum DeviceStateUpdate {
    /// Button got pressed down
    ButtonDown(u8),

    /// Button got released
    ButtonUp(u8),

    /// Encoder got pressed down
    EncoderDown(u8),

    /// Encoder was released from being pressed down
    EncoderUp(u8),

    /// Encoder was twisted
    EncoderTwist(u8, i8),

    /// El firmware mandó un DEVCFG (modo standalone). Señal para el gesto de retorno.
    DevCfg,
}

#[derive(Default)]
pub struct DeviceState {
    /// Buttons include Touch Points state
    pub buttons: Vec<bool>,
    pub encoders: Vec<bool>,
}

/// Button reader that keeps state of the device and returns events instead of full states
/// You can only have one active reader per device at a time
pub struct DeviceStateReader {
    pub protocol_version: usize,
    pub reader: Arc<Mutex<DeviceReader>>,
    pub states: Mutex<DeviceState>,
    pub process_input: fn(u8, u8) -> Result<DeviceInput, MirajazzError>,
}

impl DeviceStateReader {
    /// Checks if protocol version supports both keypress states
    pub fn supports_both_states(&self) -> bool {
        self.protocol_version > 2
    }

    /// Reads data from device
    pub async fn raw_read_data(&self, length: usize) -> Result<Vec<u8>, MirajazzError> {
        let mut buf = vec![0u8; length];

        let _size = self.reader.lock().await.read_input_report(&mut buf).await?;

        Ok(buf)
    }

    /// Reads data from device with specified timeout
    ///
    /// Returns [Some] if there was any data, returns [None] if timeout was reached before reading something
    pub async fn raw_read_data_with_timeout(
        &self,
        length: usize,
        timeout: Duration,
    ) -> Result<Option<Vec<u8>>, MirajazzError> {
        let mut buf = vec![0u8; length];

        let size = self
            .reader
            .lock()
            .await
            .read_input_report(&mut buf)
            .or(async {
                time::sleep(timeout).await;
                Ok(0)
            })
            .await?;

        if size == 0 {
            return Ok(None);
        }

        Ok(Some(buf))
    }

    /// Reads current input state from the device and calls provided function for processing
    pub async fn read_input(
        &self,
        timeout: Option<Duration>,
        process_input: fn(u8, u8) -> Result<DeviceInput, MirajazzError>,
    ) -> Result<DeviceInput, MirajazzError> {
        let data = if timeout.is_some() {
            self.raw_read_data_with_timeout(512, timeout.unwrap())
                .await?
        } else {
            Some(self.raw_read_data(512).await?)
        };

        if data.is_none() {
            return Ok(DeviceInput::NoData);
        }

        let data = data.unwrap();

        // Detección de DEVCFG: en modo standalone el firmware manda "04 DEVCFG ..." por
        // hidraw cuando se toca knob1/knob2. No tiene prefijo ACK, así que lo capturamos
        // explícitamente como señal para el gesto de "volver al software".
        // El reporte empieza con 0x04 (report-id) + "DEVCFG" = 44 45 56 43 46 47.
        const DEVCFG: &[u8] = &[0x44, 0x45, 0x56, 0x43, 0x46, 0x47];
        if data.starts_with(DEVCFG)
            || (data.len() > 1 && data[1..].starts_with(DEVCFG))
        {
            return Ok(DeviceInput::DevCfg);
        }

        // El K1 Pro (report-id 0x04) antepone el report-id al buffer leído, así que el
        // prefijo "ACK" (65 67 75) puede estar en la posición 0 o en la 1. Detectamos el
        // offset y leemos input/state relativo a él.
        // Frame esperado: [rid] 'A' 'C' 'K' 00 00 'O' 'K' 00 00 <code> <state>
        let ack_offset = if data.starts_with(&[65, 67, 75]) {
            0
        } else if data.len() > 1 && data[1..].starts_with(&[65, 67, 75]) {
            1
        } else {
            // No es un frame de input válido
            if self.protocol_version > 0 {
                return Ok(DeviceInput::NoData);
            }
            0
        };

        let input_idx = ack_offset + 9;
        let state_idx = ack_offset + 10;

        if data.len() <= state_idx {
            return Ok(DeviceInput::NoData);
        }

        let state = if self.supports_both_states() {
            data[state_idx]
        } else {
            0x1u8
        };

        Ok(process_input(data[input_idx], state)?)
    }

    /// Reads states and returns updates
    pub async fn read(
        &self,
        timeout: Option<Duration>,
    ) -> Result<Vec<DeviceStateUpdate>, MirajazzError> {
        let input = self.read_input(timeout, self.process_input).await?;

        Ok(self.input_to_updates(input).await)
    }

    async fn input_to_updates(&self, input: DeviceInput) -> Vec<DeviceStateUpdate> {
        let mut my_states = self.states.lock().await;
        let mut updates = vec![];

        match input {
            DeviceInput::ButtonStateChange(buttons) => {
                for (index, (their, mine)) in
                    zip(buttons.iter(), my_states.buttons.iter()).enumerate()
                {
                    if !self.supports_both_states() {
                        if *their {
                            updates.push(DeviceStateUpdate::ButtonDown(index as u8));
                            updates.push(DeviceStateUpdate::ButtonUp(index as u8));
                        }
                    } else if their != mine {
                        if *their {
                            updates.push(DeviceStateUpdate::ButtonDown(index as u8));
                        } else {
                            updates.push(DeviceStateUpdate::ButtonUp(index as u8));
                        }
                    }
                }

                my_states.buttons = buttons;
            }

            DeviceInput::EncoderStateChange(encoders) => {
                // El K1 Pro NO manda el release del push de knob (siempre llega state=1),
                // así que el modelo de "cambio de estado" deja el encoder trabado en
                // "presionado" y los push siguientes no generan nada. Tratamos cada
                // pulsación como momentánea: down + up inmediato.
                for (index, their) in encoders.iter().enumerate() {
                    if *their {
                        updates.push(DeviceStateUpdate::EncoderDown(index as u8));
                        updates.push(DeviceStateUpdate::EncoderUp(index as u8));
                    }
                }

                my_states.encoders = encoders;
            }

            DeviceInput::EncoderTwist(twist) => {
                for (index, change) in twist.iter().enumerate() {
                    if *change != 0 {
                        updates.push(DeviceStateUpdate::EncoderTwist(index as u8, *change));
                    }
                }
            }

            DeviceInput::DevCfg => {
                updates.push(DeviceStateUpdate::DevCfg);
            }
            _ => {}
        }

        drop(my_states);

        updates
    }
}
