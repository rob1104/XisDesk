//! Servicio de Windows (`XisDeskService`) ejecutándose como `LocalSystem` en Sesión 0.
//!
//! Permite que la interfaz principal de XisDesk abra normalmente (`asInvoker`, **sin** pedir UAC
//! al iniciar) mientras un agente auxiliar lanzado por este servicio con privilegios `SYSTEM` en
//! la sesión interactiva activa (`WTSGetActiveConsoleSessionId`) captura incluso el Escritorio
//! Seguro (`Winlogon` / UAC) y ejecuta `SendInput` en diálogos de UAC y ventanas elevadas.

use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{
    DuplicateTokenEx, GetTokenInformation, SecurityImpersonation, SetTokenInformation,
    TokenElevation, TokenPrimary, TokenSessionId, TOKEN_ADJUST_DEFAULT, TOKEN_ADJUST_SESSIONID,
    TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows::Win32::System::RemoteDesktop::WTSGetActiveConsoleSessionId;
use windows::Win32::System::Services::{
    RegisterServiceCtrlHandlerW, SetServiceStatus, StartServiceCtrlDispatcherW,
    SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP, SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP,
    SERVICE_RUNNING, SERVICE_START_PENDING, SERVICE_STATUS, SERVICE_STATUS_HANDLE, SERVICE_STOPPED,
    SERVICE_STOP_PENDING, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, OpenInputDesktop, SetThreadDesktop, DESKTOP_ACCESS_FLAGS, DESKTOP_CONTROL_FLAGS,
};
use windows::Win32::System::Threading::{
    CreateProcessAsUserW, GetCurrentProcess, OpenProcessToken, TerminateProcess, CREATE_NO_WINDOW,
    PROCESS_INFORMATION, STARTUPINFOW,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

pub const SERVICE_NAME: &str = "XisDeskService";
const SERVICE_DISPLAY_NAME: &str = "XisDesk Remote Access Service";
const CREATE_NO_WINDOW_FLAG: u32 = 0x0800_0000;
const MAXIMUM_ALLOWED: u32 = 0x0200_0000;

static SERVICE_STOP: AtomicBool = AtomicBool::new(false);
static STATUS_HANDLE: OnceLock<isize> = OnceLock::new();

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

/// Cambia el escritorio del hilo actual al escritorio de entrada activo (`Default` o `Winlogon`).
/// Necesario para capturar o enviar clics/teclas sobre el diálogo atenuado de UAC.
pub fn switch_thread_to_input_desktop() -> bool {
    unsafe {
        let access = DESKTOP_ACCESS_FLAGS(0x01FF); // GENERIC_ALL / DESKTOP_ALL_ACCESS
        let Ok(desk) = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, access) else {
            return false;
        };
        let ok = SetThreadDesktop(desk).is_ok();
        let _ = CloseDesktop(desk);
        ok
    }
}

/// Indica si el proceso actual ya cuenta con privilegios elevados (Administrador o `SYSTEM`).
pub fn is_process_elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut ret_len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

/// Consulta si `XisDeskService` está registrado en Windows.
pub fn is_service_installed() -> bool {
    Command::new("sc")
        .args(["query", SERVICE_NAME])
        .creation_flags(CREATE_NO_WINDOW_FLAG)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Consulta si `XisDeskService` está actualmente en ejecución (`RUNNING`).
pub fn is_service_running() -> bool {
    Command::new("sc")
        .args(["query", SERVICE_NAME])
        .creation_flags(CREATE_NO_WINDOW_FLAG)
        .output()
        .map(|o| {
            if !o.status.success() {
                return false;
            }
            let text = String::from_utf8_lossy(&o.stdout);
            text.contains("RUNNING")
        })
        .unwrap_or(false)
}

/// Instala (o actualiza) y arranca `XisDeskService` como `LocalSystem` (requiere elevación).
pub fn install_service(exe_path: &Path) -> Result<(), String> {
    let bin_path = format!("\"{}\" --service", exe_path.display());

    if is_service_installed() {
        let _ = Command::new("sc")
            .args(["stop", SERVICE_NAME])
            .creation_flags(CREATE_NO_WINDOW_FLAG)
            .status();
        std::thread::sleep(Duration::from_millis(600));
        let status = Command::new("sc")
            .args([
                "config",
                SERVICE_NAME,
                "binPath=",
                &bin_path,
                "start=",
                "auto",
                "obj=",
                "LocalSystem",
                "DisplayName=",
                SERVICE_DISPLAY_NAME,
            ])
            .creation_flags(CREATE_NO_WINDOW_FLAG)
            .status()
            .map_err(|e| format!("no se pudo ejecutar sc.exe config: {e}"))?;
        if !status.success() {
            return Err("sc.exe config rechazó actualizar XisDeskService".to_string());
        }
    } else {
        let status = Command::new("sc")
            .args([
                "create",
                SERVICE_NAME,
                "binPath=",
                &bin_path,
                "start=",
                "auto",
                "obj=",
                "LocalSystem",
                "DisplayName=",
                SERVICE_DISPLAY_NAME,
            ])
            .creation_flags(CREATE_NO_WINDOW_FLAG)
            .status()
            .map_err(|e| format!("no se pudo ejecutar sc.exe create: {e}"))?;
        if !status.success() {
            return Err("sc.exe create rechazó registrar XisDeskService".to_string());
        }
    }

    let _ = Command::new("sc")
        .args([
            "description",
            SERVICE_NAME,
            "Permite acceso remoto elevado y control de diálogos UAC sin solicitar permisos al abrir XisDesk.",
        ])
        .creation_flags(CREATE_NO_WINDOW_FLAG)
        .status();

    let _ = Command::new("sc")
        .args([
            "failure",
            SERVICE_NAME,
            "reset=",
            "60",
            "actions=",
            "restart/3000/restart/5000/restart/10000",
        ])
        .creation_flags(CREATE_NO_WINDOW_FLAG)
        .status();

    let start_status = Command::new("sc")
        .args(["start", SERVICE_NAME])
        .creation_flags(CREATE_NO_WINDOW_FLAG)
        .status()
        .map_err(|e| format!("no se pudo ejecutar sc.exe start: {e}"))?;
    if !start_status.success() && !is_service_running() {
        return Err("XisDeskService se registró pero no pudo iniciarse".to_string());
    }
    Ok(())
}

/// Detiene y elimina `XisDeskService` (requiere elevación).
pub fn uninstall_service() -> Result<(), String> {
    let _ = Command::new("sc")
        .args(["stop", SERVICE_NAME])
        .creation_flags(CREATE_NO_WINDOW_FLAG)
        .status();
    std::thread::sleep(Duration::from_millis(400));
    let _ = Command::new("sc")
        .args(["delete", SERVICE_NAME])
        .creation_flags(CREATE_NO_WINDOW_FLAG)
        .status();
    Ok(())
}

/// Lanza un ejecutable con elevación (`runas`) vía `ShellExecuteW`.
/// Útil para iniciar el instalador NSIS `perMachine` desde la interfaz `asInvoker` sin error 740.
pub fn launch_exe_elevated(exe_path: &Path, args: &str, show_window: bool) -> Result<(), String> {
    let verb = to_wide_null("runas");
    let file = to_wide_null(&exe_path.to_string_lossy());
    let params = to_wide_null(args);
    let show = if show_window {
        windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL
    } else {
        SW_HIDE
    };
    let res = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR(params.as_ptr()),
            None,
            show,
        )
    };
    if (res.0 as isize) <= 32 {
        return Err("El usuario canceló o Windows bloqueó la elevación".to_string());
    }
    Ok(())
}

/// Lanza `--install-service` o `--uninstall-service` pidiendo UAC una sola vez vía `ShellExecuteW`.
pub fn launch_service_admin_action(exe_path: &Path, uninstall: bool) -> Result<(), String> {
    let arg = if uninstall {
        "--uninstall-service"
    } else {
        "--install-service"
    };
    launch_exe_elevated(exe_path, arg, false)
}

fn report_status(current_state: windows::Win32::System::Services::SERVICE_STATUS_CURRENT_STATE) {
    let Some(&raw_handle) = STATUS_HANDLE.get() else {
        return;
    };
    let handle = SERVICE_STATUS_HANDLE(raw_handle as *mut _);
    let accepted = if current_state == SERVICE_START_PENDING {
        0
    } else {
        SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
    };
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: current_state,
        dwControlsAccepted: accepted,
        dwWin32ExitCode: 0,
        dwServiceSpecificExitCode: 0,
        dwCheckPoint: 0,
        dwWaitHint: if current_state == SERVICE_START_PENDING
            || current_state == SERVICE_STOP_PENDING
        {
            5000
        } else {
            0
        },
    };
    unsafe {
        let _ = SetServiceStatus(handle, &status);
    }
}

unsafe extern "system" fn service_ctrl_handler(control: u32) {
    match control {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            SERVICE_STOP.store(true, Ordering::SeqCst);
            report_status(SERVICE_STOP_PENDING);
        }
        _ => {}
    }
}

/// Lanza `exe_path --system-agent` como `LocalSystem` dentro de la sesión de consola indicada.
fn spawn_system_agent_in_session(exe_path: &Path, session_id: u32) -> Option<HANDLE> {
    unsafe {
        let mut proc_token = HANDLE::default();
        let desired = TOKEN_QUERY
            | TOKEN_DUPLICATE
            | TOKEN_ASSIGN_PRIMARY
            | TOKEN_ADJUST_SESSIONID
            | TOKEN_ADJUST_DEFAULT;
        if OpenProcessToken(GetCurrentProcess(), desired, &mut proc_token).is_err() {
            return None;
        }

        let mut primary_token = HANDLE::default();
        let dup_ok = DuplicateTokenEx(
            proc_token,
            windows::Win32::Security::TOKEN_ACCESS_MASK(MAXIMUM_ALLOWED),
            None,
            SecurityImpersonation,
            TokenPrimary,
            &mut primary_token,
        )
        .is_ok();
        let _ = CloseHandle(proc_token);
        if !dup_ok {
            return None;
        }

        let sid_ok = SetTokenInformation(
            primary_token,
            TokenSessionId,
            (&session_id as *const u32).cast(),
            size_of::<u32>() as u32,
        )
        .is_ok();
        if !sid_ok {
            let _ = CloseHandle(primary_token);
            return None;
        }

        let mut desktop = to_wide_null(r"winsta0\default");
        let mut cmd = to_wide_null(&format!("\"{}\" --system-agent", exe_path.display()));
        let mut si = STARTUPINFOW::default();
        si.cb = size_of::<STARTUPINFOW>() as u32;
        si.lpDesktop = PWSTR(desktop.as_mut_ptr());
        let mut pi = PROCESS_INFORMATION::default();

        let created = CreateProcessAsUserW(
            primary_token,
            None,
            PWSTR(cmd.as_mut_ptr()),
            None,
            None,
            false,
            CREATE_NO_WINDOW,
            None,
            None,
            &si,
            &mut pi,
        )
        .is_ok();
        let _ = CloseHandle(primary_token);
        if !created {
            return None;
        }
        let _ = CloseHandle(pi.hThread);
        Some(pi.hProcess)
    }
}

unsafe extern "system" fn service_main(_argc: u32, _argv: *mut PWSTR) {
    let svc_name = to_wide_null(SERVICE_NAME);
    let Ok(handle) =
        RegisterServiceCtrlHandlerW(PCWSTR(svc_name.as_ptr()), Some(service_ctrl_handler))
    else {
        return;
    };
    let _ = STATUS_HANDLE.set(handle.0 as isize);
    SERVICE_STOP.store(false, Ordering::SeqCst);
    report_status(SERVICE_START_PENDING);
    report_status(SERVICE_RUNNING);

    let exe_path = std::env::current_exe().unwrap_or_default();
    let mut current_session: Option<u32> = None;
    let mut agent_proc: Option<HANDLE> = None;

    while !SERVICE_STOP.load(Ordering::SeqCst) {
        let active_sid = WTSGetActiveConsoleSessionId();
        let valid_sid = active_sid != u32::MAX;

        if valid_sid && current_session != Some(active_sid) {
            if let Some(h) = agent_proc.take() {
                let _ = TerminateProcess(h, 0);
                let _ = CloseHandle(h);
            }
            agent_proc = spawn_system_agent_in_session(&exe_path, active_sid);
            current_session = Some(active_sid);
        } else if valid_sid && agent_proc.is_none() {
            agent_proc = spawn_system_agent_in_session(&exe_path, active_sid);
        }

        // Comprobar si el agente murió para relanzarlo automáticamente.
        if let Some(h) = agent_proc {
            let wait = windows::Win32::System::Threading::WaitForSingleObject(h, 1500);
            if wait == windows::Win32::Foundation::WAIT_OBJECT_0 {
                let _ = CloseHandle(h);
                agent_proc = None;
            }
        } else {
            std::thread::sleep(Duration::from_millis(1500));
        }
    }

    if let Some(h) = agent_proc.take() {
        let _ = TerminateProcess(h, 0);
        let _ = CloseHandle(h);
    }
    report_status(SERVICE_STOPPED);
}

/// Punto de entrada cuando `xisdesk-desktop.exe` se inicia con `--service` por el SCM de Windows.
pub fn run_service_dispatcher() -> Result<(), String> {
    let mut svc_name = to_wide_null(SERVICE_NAME);
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: PWSTR(svc_name.as_mut_ptr()),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    unsafe {
        StartServiceCtrlDispatcherW(table.as_ptr())
            .map_err(|e| format!("StartServiceCtrlDispatcherW falló: {e}"))
    }
}
