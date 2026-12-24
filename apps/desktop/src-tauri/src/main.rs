#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().collect();

    if args.iter().any(|a| a == "--service") {
        let _ = xisdesk_platform_windows::run_service_dispatcher();
        return;
    }

    if args.iter().any(|a| a == "--system-agent") {
        let _ = xisdesk_desktop_lib::system_agent::run_system_agent_server();
        return;
    }

    if args.iter().any(|a| a == "--install-service") {
        if let Ok(exe) = std::env::current_exe() {
            let _ = xisdesk_platform_windows::install_service(&exe);
        }
        return;
    }

    if args.iter().any(|a| a == "--uninstall-service") {
        let _ = xisdesk_platform_windows::uninstall_service();
        return;
    }

    xisdesk_desktop_lib::run()
}
