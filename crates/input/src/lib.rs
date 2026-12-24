//! Abstracción multiplataforma de entrada remota (mouse, teclado y combinaciones especiales).

use serde::{Deserialize, Serialize};
use thiserror::Error;
use xisdesk_protocol::{ChannelId, Frame, ProtocolError};

pub const MSG_INPUT_EVENT: u8 = 0x01;

pub type Result<T> = std::result::Result<T, InputError>;

#[derive(Debug, Error)]
pub enum InputError {
    #[error("plataforma no soportada para inyección de entrada: {0}")]
    UnsupportedPlatform(&'static str),

    #[error("error al inyectar evento de entrada: {0}")]
    InjectionFailed(String),

    #[error("error de protocolo de entrada: {0}")]
    Protocol(#[from] ProtocolError),

    #[error("error de serialización de evento: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("evento de entrada inválido: {0}")]
    InvalidEvent(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpecialCombo {
    CtrlAltDel,
    WinLock,
    AltTab,
    CtrlShiftEsc,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InputEvent {
    MouseMove {
        x: i32,
        y: i32,
        monitor_id: u32,
    },
    MouseButton {
        button: MouseButton,
        pressed: bool,
        #[serde(default)]
        x: Option<i32>,
        #[serde(default)]
        y: Option<i32>,
        #[serde(default)]
        monitor_id: Option<u32>,
    },
    MouseWheel {
        delta_x: i32,
        delta_y: i32,
    },
    Key {
        scan_code: u16,
        pressed: bool,
    },
    SpecialCombo {
        combo: SpecialCombo,
    },
}

/// Convierte coordenadas del viewport del cliente a la resolución del monitor remoto.
pub fn scale_coordinates(
    client_x: u32,
    client_y: u32,
    viewport_width: u32,
    viewport_height: u32,
    remote_width: u32,
    remote_height: u32,
) -> (i32, i32) {
    if viewport_width == 0 || viewport_height == 0 {
        return (0, 0);
    }
    let rx = (u64::from(client_x.min(viewport_width)) * u64::from(remote_width))
        / u64::from(viewport_width);
    let ry = (u64::from(client_y.min(viewport_height)) * u64::from(remote_height))
        / u64::from(viewport_height);
    (rx as i32, ry as i32)
}

/// Serializa un `InputEvent` en un `xisdesk_protocol::Frame` del canal `ChannelId::Input`.
pub fn encode_input_event(event: &InputEvent) -> Result<Frame> {
    let payload = serde_json::to_vec(event)?;
    Ok(Frame::new(ChannelId::Input, MSG_INPUT_EVENT, 0, payload)?)
}

/// Deserializa un `xisdesk_protocol::Frame` del canal `ChannelId::Input`.
pub fn decode_input_event(frame: &Frame) -> Result<InputEvent> {
    if frame.header.channel != ChannelId::Input {
        return Err(InputError::InvalidEvent(format!(
            "canal inesperado: {:?}",
            frame.header.channel
        )));
    }
    Ok(serde_json::from_slice(&frame.payload)?)
}

/// Interfaz de inyección de entrada implementada por cada sistema operativo.
pub trait InputBackend: Send {
    fn inject(&mut self, event: &InputEvent) -> Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_event_wire_roundtrip() -> Result<()> {
        let original = InputEvent::MouseMove {
            x: 640,
            y: 360,
            monitor_id: 0,
        };
        let wire = encode_input_event(&original)?;
        let decoded = decode_input_event(&wire)?;
        assert_eq!(decoded, original);
        Ok(())
    }

    #[test]
    fn scales_viewport_to_remote_monitor() {
        assert_eq!(
            scale_coordinates(480, 270, 960, 540, 1920, 1080),
            (960, 540)
        );
        assert_eq!(scale_coordinates(0, 0, 0, 0, 1920, 1080), (0, 0));
    }
}
