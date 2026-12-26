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

pub const SERVICE_NAME: &str = "XisDeskService";

pub fn switch_thread_to_input_desktop() -> bool {
    false
}

pub fn is_process_elevated() -> bool {
    false
}

pub fn is_service_installed() -> bool {
    false
}

pub fn is_service_running() -> bool {
    false
}

pub fn install_service(_exe_path: &std::path::Path) -> Result<(), String> {
    Err("El servicio elevado solo está disponible en Windows".to_string())
}

pub fn uninstall_service() -> Result<(), String> {
    Err("El servicio elevado solo está disponible en Windows".to_string())
}

pub fn launch_exe_elevated(
    _exe_path: &std::path::Path,
    _args: &str,
    _show_window: bool,
) -> Result<(), String> {
    Err("La elevación solo está disponible en Windows".to_string())
}

pub fn launch_service_admin_action(
    _exe_path: &std::path::Path,
    _uninstall: bool,
) -> Result<(), String> {
    Err("El servicio elevado solo está disponible en Windows".to_string())
}

pub fn run_service_dispatcher() -> Result<(), String> {
    Err("El servicio elevado solo está disponible en Windows".to_string())
}
