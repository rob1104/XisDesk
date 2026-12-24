//! Agente local con privilegios `SYSTEM` (`--system-agent`) y cliente loopback para XisDesk.
//!
//! El servicio `XisDeskService` (Sesión 0) mantiene una instancia de `xisdesk-desktop.exe --system-agent`
//! dentro de la sesión interactiva activa (`winsta0\default`). Cuando la interfaz principal
//! (`asInvoker`, sin UAC al abrir) necesita capturar un diálogo protegido de UAC (`Winlogon`)
//! o inyectar clics/teclado sobre una ventana elevada, se comunica por `127.0.0.1:47621`.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

use xisdesk_capture::{CaptureBackend, MonitorInfo, PixelFormat, RawFrame};
use xisdesk_input::{InputBackend, InputEvent};
use xisdesk_platform_windows::{
    is_process_elevated, switch_thread_to_input_desktop, WindowsDxgiCapture, WindowsSendInput,
};

pub const SYSTEM_AGENT_ADDR: &str = "127.0.0.1:47621";

const CMD_PING: u8 = 1;
const CMD_CAPTURE_FRAME: u8 = 2;
const CMD_INJECT_INPUT: u8 = 3;
const CMD_LIST_MONITORS: u8 = 4;

const STATUS_OK: u8 = 0;
const STATUS_ERR: u8 = 1;

fn write_msg(stream: &mut TcpStream, tag: u8, payload: &[u8]) -> std::io::Result<()> {
    let mut header = [0u8; 5];
    header[0] = tag;
    header[1..5].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    stream.write_all(&header)?;
    if !payload.is_empty() {
        stream.write_all(payload)?;
    }
    Ok(())
}

fn read_msg(stream: &mut TcpStream, max_len: usize) -> std::io::Result<(u8, Vec<u8>)> {
    let mut header = [0u8; 5];
    stream.read_exact(&mut header)?;
    let tag = header[0];
    let len = u32::from_le_bytes([header[1], header[2], header[3], header[4]]) as usize;
    if len > max_len {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "payload demasiado grande",
        ));
    }
    let mut buf = vec![0u8; len];
    if len > 0 {
        stream.read_exact(&mut buf)?;
    }
    Ok((tag, buf))
}

fn handle_agent_client(mut stream: TcpStream) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let mut capture = WindowsDxgiCapture::new();
    let mut input = WindowsSendInput::new();

    loop {
        let Ok((cmd, payload)) = read_msg(&mut stream, 4 * 1024 * 1024) else {
            break;
        };
        match cmd {
            CMD_PING => {
                let elevated = if is_process_elevated() { 1u8 } else { 0u8 };
                if write_msg(&mut stream, STATUS_OK, &[elevated]).is_err() {
                    break;
                }
            }
            CMD_LIST_MONITORS => {
                let _ = switch_thread_to_input_desktop();
                let resp = match capture.list_monitors() {
                    Ok(list) => serde_json::to_vec(&list).ok(),
                    Err(_) => None,
                };
                match resp {
                    Some(json) => {
                        if write_msg(&mut stream, STATUS_OK, &json).is_err() {
                            break;
                        }
                    }
                    None => {
                        if write_msg(&mut stream, STATUS_ERR, &[]).is_err() {
                            break;
                        }
                    }
                }
            }
            CMD_CAPTURE_FRAME => {
                let monitor_id = if payload.len() >= 4 {
                    u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]])
                } else {
                    0
                };
                let _ = switch_thread_to_input_desktop();
                let _ = capture.select_monitor(monitor_id);
                match capture.capture_frame() {
                    Ok(frame) => {
                        let mut out = Vec::with_capacity(12 + frame.data.len());
                        out.extend_from_slice(&frame.width.to_le_bytes());
                        out.extend_from_slice(&frame.height.to_le_bytes());
                        out.extend_from_slice(&(frame.stride as u32).to_le_bytes());
                        out.extend_from_slice(&frame.data);
                        if write_msg(&mut stream, STATUS_OK, &out).is_err() {
                            break;
                        }
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        if write_msg(&mut stream, STATUS_ERR, msg.as_bytes()).is_err() {
                            break;
                        }
                    }
                }
            }
            CMD_INJECT_INPUT => {
                let _ = switch_thread_to_input_desktop();
                let ok = serde_json::from_slice::<InputEvent>(&payload)
                    .ok()
                    .and_then(|ev| input.inject(&ev).ok())
                    .is_some();
                let status = if ok { STATUS_OK } else { STATUS_ERR };
                if write_msg(&mut stream, status, &[]).is_err() {
                    break;
                }
            }
            _ => {
                if write_msg(&mut stream, STATUS_ERR, &[]).is_err() {
                    break;
                }
            }
        }
    }
}

/// Ejecuta el servidor loopback del agente `SYSTEM` (`--system-agent`).
pub fn run_system_agent_server() -> Result<(), String> {
    let listener = loop {
        match TcpListener::bind(SYSTEM_AGENT_ADDR) {
            Ok(l) => break l,
            Err(_) => std::thread::sleep(Duration::from_millis(1000)),
        }
    };

    for incoming in listener.incoming().flatten() {
        std::thread::spawn(move || handle_agent_client(incoming));
    }
    Ok(())
}

/// Cliente ligero y reconectable desde `session_runner.rs` hacia el agente `SYSTEM`.
pub struct SystemAgentClient {
    stream: Option<TcpStream>,
}

impl Default for SystemAgentClient {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemAgentClient {
    pub fn new() -> Self {
        Self { stream: None }
    }

    fn ensure_connected(&mut self) -> Option<&mut TcpStream> {
        if self.stream.is_none() {
            let addr: SocketAddr = SYSTEM_AGENT_ADDR.parse().ok()?;
            let s = TcpStream::connect_timeout(&addr, Duration::from_millis(120)).ok()?;
            let _ = s.set_nodelay(true);
            let _ = s.set_read_timeout(Some(Duration::from_millis(900)));
            let _ = s.set_write_timeout(Some(Duration::from_millis(400)));
            self.stream = Some(s);
        }
        self.stream.as_mut()
    }

    fn reset(&mut self) {
        self.stream = None;
    }

    pub fn ping() -> bool {
        let Ok(addr) = SYSTEM_AGENT_ADDR.parse::<SocketAddr>() else {
            return false;
        };
        let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_millis(120)) else {
            return false;
        };
        let _ = s.set_nodelay(true);
        let _ = s.set_read_timeout(Some(Duration::from_millis(250)));
        let _ = s.set_write_timeout(Some(Duration::from_millis(250)));
        if write_msg(&mut s, CMD_PING, &[]).is_err() {
            return false;
        }
        matches!(read_msg(&mut s, 64), Ok((STATUS_OK, data)) if data.first().copied() == Some(1))
    }

    pub fn list_monitors(&mut self) -> Option<Vec<MonitorInfo>> {
        let s = self.ensure_connected()?;
        if write_msg(s, CMD_LIST_MONITORS, &[]).is_err() {
            self.reset();
            return None;
        }
        match read_msg(s, 256 * 1024) {
            Ok((STATUS_OK, data)) => serde_json::from_slice(&data).ok(),
            _ => {
                self.reset();
                None
            }
        }
    }

    pub fn capture_frame(&mut self, monitor_id: u32) -> Option<RawFrame> {
        let s = self.ensure_connected()?;
        if write_msg(s, CMD_CAPTURE_FRAME, &monitor_id.to_le_bytes()).is_err() {
            self.reset();
            return None;
        }
        match read_msg(s, 64 * 1024 * 1024) {
            Ok((STATUS_OK, data)) if data.len() >= 12 => {
                let width = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
                let height = u32::from_le_bytes([data[4], data[5], data[6], data[7]]);
                let stride = u32::from_le_bytes([data[8], data[9], data[10], data[11]]) as usize;
                let pixels = data[12..].to_vec();
                Some(RawFrame {
                    monitor_id,
                    width,
                    height,
                    stride,
                    format: PixelFormat::Bgra8,
                    timestamp_us: 0,
                    data: pixels,
                })
            }
            _ => {
                self.reset();
                None
            }
        }
    }

    pub fn inject_input(&mut self, event: &InputEvent) -> bool {
        let Ok(payload) = serde_json::to_vec(event) else {
            return false;
        };
        let Some(s) = self.ensure_connected() else {
            return false;
        };
        if write_msg(s, CMD_INJECT_INPUT, &payload).is_err() {
            self.reset();
            return false;
        }
        match read_msg(s, 1024) {
            Ok((STATUS_OK, _)) => true,
            _ => {
                self.reset();
                false
            }
        }
    }
}
