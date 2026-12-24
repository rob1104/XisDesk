use xisdesk_capture::{CaptureBackend, CaptureError, MonitorInfo, RawFrame};
use xisdesk_input::{InputBackend, InputError, InputEvent};

/// Stub seguro para plataformas no-Windows (p. ej. Linux CI y desarrollo de servidores).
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
        false
    }

    pub fn selected_monitor(&self) -> u32 {
        self.selected_monitor
    }
}

impl CaptureBackend for WindowsDxgiCapture {
    fn list_monitors(&self) -> xisdesk_capture::Result<Vec<MonitorInfo>> {
        Err(CaptureError::UnsupportedPlatform(
            "la captura nativa requiere Windows 10/11",
        ))
    }

    fn select_monitor(&mut self, monitor_id: u32) -> xisdesk_capture::Result<()> {
        self.selected_monitor = monitor_id;
        Ok(())
    }

    fn capture_frame(&mut self) -> xisdesk_capture::Result<RawFrame> {
        Err(CaptureError::UnsupportedPlatform(
            "la captura nativa requiere Windows 10/11",
        ))
    }
}

#[derive(Debug, Default)]
pub struct WindowsSendInput;

impl WindowsSendInput {
    pub fn new() -> Self {
        Self
    }

    pub fn is_supported() -> bool {
        false
    }
}

impl InputBackend for WindowsSendInput {
    fn inject(&mut self, _event: &InputEvent) -> xisdesk_input::Result<()> {
        Err(InputError::UnsupportedPlatform(
            "la inyección SendInput requiere Windows 10/11",
        ))
    }
}

pub fn get_clipboard_sequence_number() -> u32 {
    0
}

pub fn get_clipboard_files() -> Vec<std::path::PathBuf> {
    Vec::new()
}

pub fn set_clipboard_files(_paths: &[std::path::PathBuf]) -> Result<(), String> {
    Ok(())
}

pub fn set_system_hotkey_grab_enabled(_enabled: bool) {}

pub fn start_system_hotkey_hook(_on_key: impl Fn(u16, bool) + Send + Sync + 'static) {}
