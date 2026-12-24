use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, OnceLock};

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId,
    SetWindowsHookExW, TranslateMessage, HHOOK, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_INJECTED,
    MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

type HotkeyCallback = Arc<dyn Fn(u16, bool) + Send + Sync + 'static>;

static GRAB_ENABLED: AtomicBool = AtomicBool::new(false);
static WIN_HELD: AtomicBool = AtomicBool::new(false);
static LAST_WIN_COMBO_SCAN: AtomicU16 = AtomicU16::new(0);
static HOOK_STARTED: AtomicBool = AtomicBool::new(false);
static CALLBACK: OnceLock<HotkeyCallback> = OnceLock::new();

const VK_TAB: u32 = 0x09;
const VK_ESCAPE: u32 = 0x1B;
const VK_LWIN: u32 = 0x5B;
const VK_RWIN: u32 = 0x5C;
const VK_CONTROL: i32 = 0x11;
const VK_MENU: i32 = 0x12;

/// Activa o desactiva la captura de combinaciones de sistema (`Win+R`, `Win+E`, `Alt+Tab`, etc.)
/// mientras la ventana de XisDesk tenga el foco.
pub fn set_system_hotkey_grab_enabled(enabled: bool) {
    GRAB_ENABLED.store(enabled, Ordering::SeqCst);
    if !enabled {
        WIN_HELD.store(false, Ordering::SeqCst);
        LAST_WIN_COMBO_SCAN.store(0, Ordering::SeqCst);
    }
}

/// Inicia una única vez el hilo con `WH_KEYBOARD_LL` para reenviar combinaciones del sistema
/// al equipo remoto cuando XisDesk esté enfocado y en sesión remota.
pub fn start_system_hotkey_hook(on_key: impl Fn(u16, bool) + Send + Sync + 'static) {
    let _ = CALLBACK.set(Arc::new(on_key));
    if HOOK_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("xisdesk-keyhook".to_string())
        .spawn(|| unsafe {
            let Ok(_hook) = SetWindowsHookExW(
                WH_KEYBOARD_LL,
                Some(ll_keyboard_proc),
                HINSTANCE::default(),
                0,
            ) else {
                return;
            };
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
}

fn is_our_window_foreground() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() {
            return false;
        }
        let mut fg_pid = 0u32;
        let _ = GetWindowThreadProcessId(fg, Some(&mut fg_pid));
        fg_pid == std::process::id()
    }
}

fn is_vk_down(vk: i32) -> bool {
    unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
}

unsafe extern "system" fn ll_keyboard_proc(ncode: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if ncode < 0 || !GRAB_ENABLED.load(Ordering::Relaxed) {
        return CallNextHookEx(HHOOK::default(), ncode, wparam, lparam);
    }

    let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
    if (kb.flags.0 & LLKHF_INJECTED.0) != 0 {
        return CallNextHookEx(HHOOK::default(), ncode, wparam, lparam);
    }

    if !is_our_window_foreground() {
        WIN_HELD.store(false, Ordering::Relaxed);
        LAST_WIN_COMBO_SCAN.store(0, Ordering::Relaxed);
        return CallNextHookEx(HHOOK::default(), ncode, wparam, lparam);
    }

    let msg = wparam.0 as u32;
    let pressed = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
    let released = matches!(msg, WM_KEYUP | WM_SYSKEYUP);
    if !pressed && !released {
        return CallNextHookEx(HHOOK::default(), ncode, wparam, lparam);
    }

    let scan_code: u16 = match kb.vkCode {
        VK_LWIN => 0xE05B,
        VK_RWIN => 0xE05C,
        _ => {
            let mut sc = (kb.scanCode & 0xFF) as u16;
            if (kb.flags.0 & LLKHF_EXTENDED.0) != 0 {
                sc |= 0xE000;
            }
            sc
        }
    };

    let mut intercept = false;

    if kb.vkCode == VK_LWIN || kb.vkCode == VK_RWIN {
        WIN_HELD.store(pressed, Ordering::SeqCst);
        intercept = true;
    } else if WIN_HELD.load(Ordering::SeqCst) {
        if pressed {
            LAST_WIN_COMBO_SCAN.store(scan_code, Ordering::SeqCst);
        } else if LAST_WIN_COMBO_SCAN.load(Ordering::SeqCst) == scan_code {
            LAST_WIN_COMBO_SCAN.store(0, Ordering::SeqCst);
        }
        intercept = true;
    } else if released && scan_code != 0 && LAST_WIN_COMBO_SCAN.load(Ordering::SeqCst) == scan_code
    {
        // Si el usuario soltó la tecla Win justo antes de soltar la tecla secundaria (ej. R en Win+R),
        // reenviar igualmente el keyup al remoto para que no quede presionada.
        LAST_WIN_COMBO_SCAN.store(0, Ordering::SeqCst);
        intercept = true;
    } else if (kb.vkCode == VK_TAB && is_vk_down(VK_MENU))
        || (kb.vkCode == VK_ESCAPE && (is_vk_down(VK_MENU) || is_vk_down(VK_CONTROL)))
    {
        intercept = true;
    }

    if intercept && scan_code != 0 {
        if let Some(cb) = CALLBACK.get() {
            cb(scan_code, pressed);
        }
        return LRESULT(1);
    }

    CallNextHookEx(HHOOK::default(), ncode, wparam, lparam)
}
