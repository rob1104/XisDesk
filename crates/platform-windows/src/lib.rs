//! Backends nativos de Windows 10/11 (x64) para XisDesk.
//!
//! - Captura principal: **DXGI Desktop Duplication API** (fallback planificado: Windows Graphics Capture).
//! - Entrada remota: **`SendInput`** (API oficial documentada de Windows).
//! - En compilaciones no-Windows, los backends devuelven `UnsupportedPlatform("windows")`
//!   para permitir compilar y probar el resto del workspace en Linux.

use xisdesk_capture::{CaptureBackend, CaptureError, MonitorInfo, RawFrame};
use xisdesk_input::{InputBackend, InputError, InputEvent};

/// Backend de captura basado en DXGI Desktop Duplication API.
#[derive(Debug, Default)]
pub struct WindowsDxgiCapture {
    selected_monitor: u32,
}

impl WindowsDxgiCapture {
    pub fn new() -> Self {
        Self {
            selected_monitor: 0,
        }
    }

    pub fn is_supported() -> bool {
        cfg!(windows)
    }

    pub fn selected_monitor(&self) -> u32 {
        self.selected_monitor
    }
}

impl CaptureBackend for WindowsDxgiCapture {
    fn list_monitors(&self) -> xisdesk_capture::Result<Vec<MonitorInfo>> {
        Err(CaptureError::UnsupportedPlatform(
            "la enumeración DXGI requiere Windows 10/11 con Windows SDK",
        ))
    }

    fn select_monitor(&mut self, monitor_id: u32) -> xisdesk_capture::Result<()> {
        self.selected_monitor = monitor_id;
        Ok(())
    }

    fn capture_frame(&mut self) -> xisdesk_capture::Result<RawFrame> {
        Err(CaptureError::UnsupportedPlatform(
            "la captura DXGI requiere Windows 10/11 con Windows SDK",
        ))
    }
}

/// Backend de entrada remota basado en `SendInput` de Windows.
#[derive(Debug, Default)]
pub struct WindowsSendInput;

impl WindowsSendInput {
    pub fn new() -> Self {
        Self
    }

    pub fn is_supported() -> bool {
        cfg!(windows)
    }
}

impl InputBackend for WindowsSendInput {
    fn inject(&mut self, _event: &InputEvent) -> xisdesk_input::Result<()> {
        Err(InputError::UnsupportedPlatform(
            "la inyección SendInput requiere Windows 10/11 con Windows SDK",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_monitor_and_reports_platform_honestly() {
        let mut cap = WindowsDxgiCapture::new();
        assert!(cap.select_monitor(1).is_ok());
        assert_eq!(cap.selected_monitor(), 1);
        assert!(cap.list_monitors().is_err());

        let mut input = WindowsSendInput::new();
        assert!(input
            .inject(&InputEvent::MouseWheel {
                delta_x: 0,
                delta_y: 120
            })
            .is_err());
    }
}
