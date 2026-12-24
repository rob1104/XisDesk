use std::mem::size_of;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{BOOL, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
    EnumDisplayMonitors, GetDC, GetDIBits, GetMonitorInfoW, ReleaseDC, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC, HMONITOR, MONITORINFOEXW, SRCCOPY,
};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, OpenInputDesktop, SetThreadDesktop, DESKTOP_ACCESS_FLAGS, DESKTOP_CONTROL_FLAGS,
};
use xisdesk_capture::{
    CaptureBackend, CaptureError, MonitorInfo, PixelFormat, RawFrame, ALL_MONITORS_ID,
};

/// Captura de pantalla nativa para Windows 10/11 con soporte real de múltiples monitores
/// y modo virtual "Todas las pantallas" (`ALL_MONITORS_ID`).
#[derive(Debug)]
pub struct WindowsDxgiCapture {
    selected_monitor: u32,
    /// Buffer reutilizable para evitar asignar varios MB en cada frame.
    scratch_buf: Vec<u8>,
    /// Caché de monitores para no invocar `EnumDisplayMonitors` 60 veces por segundo.
    cached_monitors: Vec<MonitorInfo>,
    last_monitor_refresh: Option<Instant>,
}

impl Default for WindowsDxgiCapture {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsDxgiCapture {
    pub fn new() -> Self {
        Self {
            selected_monitor: 0,
            scratch_buf: Vec::new(),
            cached_monitors: Vec::new(),
            last_monitor_refresh: None,
        }
    }

    pub fn is_supported() -> bool {
        true
    }

    pub fn selected_monitor(&self) -> u32 {
        self.selected_monitor
    }

    fn get_monitors_cached(&mut self) -> &[MonitorInfo] {
        let stale = self
            .last_monitor_refresh
            .map(|t| t.elapsed() >= Duration::from_secs(3))
            .unwrap_or(true);
        if stale || self.cached_monitors.is_empty() {
            self.cached_monitors = build_monitor_list();
            self.last_monitor_refresh = Some(Instant::now());
        }
        &self.cached_monitors
    }
}

struct EnumContext {
    monitors: Vec<MonitorInfo>,
}

unsafe extern "system" fn enum_monitor_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut EnumContext);
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;

    if GetMonitorInfoW(hmonitor, &mut info.monitorInfo).as_bool() {
        let rc = info.monitorInfo.rcMonitor;
        let width = (rc.right - rc.left).max(0) as u32;
        let height = (rc.bottom - rc.top).max(0) as u32;
        let is_primary = (info.monitorInfo.dwFlags & 1) != 0; // MONITORINFOF_PRIMARY
        let raw_name = &info.szDevice;
        let name_end = raw_name
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(raw_name.len());
        let name = String::from_utf16_lossy(&raw_name[..name_end]);

        ctx.monitors.push(MonitorInfo {
            id: ctx.monitors.len() as u32,
            name,
            width,
            height,
            offset_x: rc.left,
            offset_y: rc.top,
            is_primary,
            refresh_rate_hz: 60,
        });
    }

    BOOL(1)
}

fn build_monitor_list() -> Vec<MonitorInfo> {
    let mut ctx = EnumContext {
        monitors: Vec::new(),
    };
    let ptr = (&mut ctx as *mut EnumContext) as isize;
    unsafe {
        let _ = EnumDisplayMonitors(HDC::default(), None, Some(enum_monitor_proc), LPARAM(ptr));
    }

    // Si hay 2 o más monitores físicos, agregar opción virtual "Todas las pantallas".
    if ctx.monitors.len() > 1 {
        let min_x = ctx.monitors.iter().map(|m| m.offset_x).min().unwrap_or(0);
        let min_y = ctx.monitors.iter().map(|m| m.offset_y).min().unwrap_or(0);
        let max_x = ctx
            .monitors
            .iter()
            .map(|m| m.offset_x + m.width as i32)
            .max()
            .unwrap_or(0);
        let max_y = ctx
            .monitors
            .iter()
            .map(|m| m.offset_y + m.height as i32)
            .max()
            .unwrap_or(0);
        ctx.monitors.push(MonitorInfo {
            id: ALL_MONITORS_ID,
            name: "Todas las pantallas".to_string(),
            width: (max_x - min_x).max(1) as u32,
            height: (max_y - min_y).max(1) as u32,
            offset_x: min_x,
            offset_y: min_y,
            is_primary: false,
            refresh_rate_hz: 60,
        });
    }

    ctx.monitors
}

impl CaptureBackend for WindowsDxgiCapture {
    fn list_monitors(&self) -> xisdesk_capture::Result<Vec<MonitorInfo>> {
        Ok(build_monitor_list())
    }

    fn select_monitor(&mut self, monitor_id: u32) -> xisdesk_capture::Result<()> {
        if self.selected_monitor == monitor_id && !self.cached_monitors.is_empty() {
            return Ok(());
        }
        let monitors = self.list_monitors()?;
        self.cached_monitors = monitors;
        self.last_monitor_refresh = Some(Instant::now());
        if self.cached_monitors.iter().any(|m| m.id == monitor_id) {
            self.selected_monitor = monitor_id;
            Ok(())
        } else {
            Err(CaptureError::MonitorNotFound(monitor_id))
        }
    }

    fn capture_frame(&mut self) -> xisdesk_capture::Result<RawFrame> {
        let selected = self.selected_monitor;
        let monitor = self
            .get_monitors_cached()
            .iter()
            .find(|m| m.id == selected)
            .cloned()
            .ok_or(CaptureError::MonitorNotFound(selected))?;

        let width = monitor.width as i32;
        let height = monitor.height as i32;
        let stride = (monitor.width as usize) * 4;
        let needed = stride * (monitor.height as usize);
        if self.scratch_buf.len() != needed {
            self.scratch_buf.resize(needed, 0);
        }

        let capture_once = |buf: &mut [u8]| -> bool {
            unsafe {
                let screen_dc = GetDC(None);
                if screen_dc.is_invalid() {
                    return false;
                }
                let mem_dc = CreateCompatibleDC(screen_dc);
                let bitmap = CreateCompatibleBitmap(screen_dc, width, height);
                let old_obj = SelectObject(mem_dc, bitmap);

                let blt_res = BitBlt(
                    mem_dc,
                    0,
                    0,
                    width,
                    height,
                    screen_dc,
                    monitor.offset_x,
                    monitor.offset_y,
                    SRCCOPY,
                );

                let mut bi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: width,
                        biHeight: -height, // top-down
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };

                let lines = if blt_res.is_ok() {
                    GetDIBits(
                        mem_dc,
                        bitmap,
                        0,
                        monitor.height,
                        Some(buf.as_mut_ptr().cast()),
                        &mut bi,
                        DIB_RGB_COLORS,
                    )
                } else {
                    0
                };

                SelectObject(mem_dc, old_obj);
                let _ = DeleteObject(bitmap);
                let _ = DeleteDC(mem_dc);
                ReleaseDC(None, screen_dc);

                blt_res.is_ok() && lines > 0
            }
        };

        if !capture_once(&mut self.scratch_buf) {
            // Si saltó UAC o cambio de escritorio seguro, intentar acoplar el hilo al escritorio de entrada.
            let synced = unsafe {
                let access = DESKTOP_ACCESS_FLAGS(0x0001 | 0x0080 | 0x0100);
                if let Ok(desk) = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, access) {
                    let ok = SetThreadDesktop(desk).is_ok();
                    let _ = CloseDesktop(desk);
                    ok
                } else {
                    false
                }
            };
            if !synced || !capture_once(&mut self.scratch_buf) {
                return Err(CaptureError::Codec("UAC_SECURE_DESKTOP".to_string()));
            }
        }

        let timestamp_us = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_micros() as u64)
            .unwrap_or(0);

        Ok(RawFrame {
            monitor_id: monitor.id,
            width: monitor.width,
            height: monitor.height,
            stride,
            format: PixelFormat::Bgra8,
            timestamp_us,
            data: self.scratch_buf.clone(),
        })
    }
}
