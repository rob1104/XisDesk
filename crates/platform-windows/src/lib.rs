//! Backends nativos de Windows 10/11 (x64) para XisDesk.
//!
//! - Entrada remota (`#[cfg(windows)]`): **`SendInput`** (API oficial documentada de Windows).
//! - Captura inicial MVP (`#[cfg(windows)]`): enumeración real de monitores (`EnumDisplayMonitors`)
//!   y captura BGRA8 (`BitBlt`), dejando aislada la ruta para acelerar con **DXGI Desktop Duplication**
//!   y **Windows Graphics Capture** en pruebas nativas sobre Windows 11.
//! - En compilaciones no-Windows, se expone `non_windows` sin código `unsafe`, devolviendo
//!   `UnsupportedPlatform` para mantener compilación y tests en Linux.

#![cfg_attr(windows, allow(unsafe_code))]

#[cfg(not(windows))]
mod non_windows;
#[cfg(not(windows))]
pub use non_windows::{
    get_clipboard_files, get_clipboard_sequence_number, install_service, is_process_elevated,
    is_service_installed, is_service_running, launch_exe_elevated, launch_service_admin_action,
    run_service_dispatcher, set_clipboard_files, set_system_hotkey_grab_enabled,
    start_system_hotkey_hook, switch_thread_to_input_desktop, uninstall_service,
    WindowsDxgiCapture, WindowsSendInput, SERVICE_NAME,
};

#[cfg(windows)]
mod win_capture;
#[cfg(windows)]
mod win_clipboard;
#[cfg(windows)]
mod win_input;
#[cfg(windows)]
mod win_keyhook;
#[cfg(windows)]
mod win_service;
#[cfg(windows)]
pub use win_capture::WindowsDxgiCapture;
#[cfg(windows)]
pub use win_clipboard::{get_clipboard_files, get_clipboard_sequence_number, set_clipboard_files};
#[cfg(windows)]
pub use win_input::WindowsSendInput;
#[cfg(windows)]
pub use win_keyhook::{set_system_hotkey_grab_enabled, start_system_hotkey_hook};
#[cfg(windows)]
pub use win_service::{
    install_service, is_process_elevated, is_service_installed, is_service_running,
    launch_exe_elevated, launch_service_admin_action, run_service_dispatcher,
    switch_thread_to_input_desktop, uninstall_service, SERVICE_NAME,
};

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;
    use xisdesk_capture::CaptureBackend;
    use xisdesk_input::{InputBackend, InputEvent};

    #[test]
    fn non_windows_selects_monitor_and_reports_unsupported() {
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
