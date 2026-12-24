use std::mem::size_of;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MOUSEEVENTF_ABSOLUTE,
    MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN,
    MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT,
    MOUSE_EVENT_FLAGS, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};
use xisdesk_input::{InputBackend, InputError, InputEvent, MouseButton, SpecialCombo};

/// Backend de entrada remota real usando la API oficial `SendInput` de Windows 10/11.
#[derive(Debug, Default)]
pub struct WindowsSendInput;

impl WindowsSendInput {
    pub fn new() -> Self {
        Self
    }

    pub fn is_supported() -> bool {
        true
    }
}

fn send_inputs(inputs: &[INPUT]) -> xisdesk_input::Result<()> {
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        return Err(InputError::InjectionFailed(format!(
            "SendInput solo envió {sent}/{} eventos",
            inputs.len()
        )));
    }
    Ok(())
}

fn mouse_input(dx: i32, dy: i32, mouse_data: u32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: mouse_data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn key_scan_input(scan_code: u16, pressed: bool) -> INPUT {
    let mut flags: KEYBD_EVENT_FLAGS = KEYEVENTF_SCANCODE;
    let raw_scan = if (scan_code & 0xFF00) == 0xE000 {
        flags |= KEYEVENTF_EXTENDEDKEY;
        scan_code & 0x00FF
    } else {
        scan_code
    };
    if !pressed {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: raw_scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn key_vk_input(vk: u16, pressed: bool) -> INPUT {
    let flags = if pressed {
        KEYBD_EVENT_FLAGS(0)
    } else {
        KEYEVENTF_KEYUP
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn normalize_virtual_coords(x: i32, y: i32) -> (i32, i32) {
    let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1);
    let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1);

    let norm_x = ((i64::from(x - vx) * 65_535) / i64::from(vw)).clamp(0, 65_535) as i32;
    let norm_y = ((i64::from(y - vy) * 65_535) / i64::from(vh)).clamp(0, 65_535) as i32;
    (norm_x, norm_y)
}

impl InputBackend for WindowsSendInput {
    fn inject(&mut self, event: &InputEvent) -> xisdesk_input::Result<()> {
        match *event {
            InputEvent::MouseMove { x, y, .. } => {
                let (norm_x, norm_y) = normalize_virtual_coords(x, y);
                send_inputs(&[mouse_input(
                    norm_x,
                    norm_y,
                    0,
                    MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                )])
            }
            InputEvent::MouseButton {
                button,
                pressed,
                x,
                y,
                ..
            } => {
                let (flags, data) = match (button, pressed) {
                    (MouseButton::Left, true) => (MOUSEEVENTF_LEFTDOWN, 0),
                    (MouseButton::Left, false) => (MOUSEEVENTF_LEFTUP, 0),
                    (MouseButton::Right, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
                    (MouseButton::Right, false) => (MOUSEEVENTF_RIGHTUP, 0),
                    (MouseButton::Middle, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
                    (MouseButton::Middle, false) => (MOUSEEVENTF_MIDDLEUP, 0),
                    (MouseButton::Back, true) => (MOUSEEVENTF_XDOWN, 1),
                    (MouseButton::Back, false) => (MOUSEEVENTF_XUP, 1),
                    (MouseButton::Forward, true) => (MOUSEEVENTF_XDOWN, 2),
                    (MouseButton::Forward, false) => (MOUSEEVENTF_XUP, 2),
                };
                if let (Some(cx), Some(cy)) = (x, y) {
                    let (norm_x, norm_y) = normalize_virtual_coords(cx, cy);
                    send_inputs(&[
                        mouse_input(
                            norm_x,
                            norm_y,
                            0,
                            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                        ),
                        mouse_input(0, 0, data, flags),
                    ])
                } else {
                    send_inputs(&[mouse_input(0, 0, data, flags)])
                }
            }
            InputEvent::MouseWheel { delta_x, delta_y } => {
                let mut inputs = Vec::with_capacity(2);
                if delta_y != 0 {
                    inputs.push(mouse_input(0, 0, delta_y as u32, MOUSEEVENTF_WHEEL));
                }
                if delta_x != 0 {
                    inputs.push(mouse_input(0, 0, delta_x as u32, MOUSEEVENTF_HWHEEL));
                }
                if inputs.is_empty() {
                    Ok(())
                } else {
                    send_inputs(&inputs)
                }
            }
            InputEvent::Key { scan_code, pressed } => {
                send_inputs(&[key_scan_input(scan_code, pressed)])
            }
            InputEvent::SpecialCombo { combo } => match combo {
                SpecialCombo::CtrlAltDel => Err(InputError::InjectionFailed(
                    "Ctrl+Alt+Supr (SAS) requiere el servicio privilegiado de Windows (Fase 8)"
                        .to_string(),
                )),
                SpecialCombo::CtrlShiftEsc => send_inputs(&[
                    key_vk_input(0x11, true), // VK_CONTROL
                    key_vk_input(0x10, true), // VK_SHIFT
                    key_vk_input(0x1B, true), // VK_ESCAPE
                    key_vk_input(0x1B, false),
                    key_vk_input(0x10, false),
                    key_vk_input(0x11, false),
                ]),
                SpecialCombo::AltTab => send_inputs(&[
                    key_vk_input(0x12, true), // VK_MENU (Alt)
                    key_vk_input(0x09, true), // VK_TAB
                    key_vk_input(0x09, false),
                    key_vk_input(0x12, false),
                ]),
                SpecialCombo::WinLock => send_inputs(&[
                    key_vk_input(0x5B, true), // VK_LWIN
                    key_vk_input(0x4C, true), // 'L'
                    key_vk_input(0x4C, false),
                    key_vk_input(0x5B, false),
                ]),
            },
        }
    }
}
