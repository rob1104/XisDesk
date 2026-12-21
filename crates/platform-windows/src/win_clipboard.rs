//! Portapapeles nativo de archivos (`CF_HDROP`) para Windows 10/11 usando APIs oficiales Win32.
//! Permite copiar archivos con `Ctrl+C` en el Explorador de un equipo y pegarlos con `Ctrl+V`
//! directamente en cualquier carpeta o Escritorio del otro equipo (igual que AnyDesk).

use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::time::Duration;

use windows::Win32::Foundation::{BOOL, HANDLE, HGLOBAL, POINT};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::Shell::{DragQueryFileW, DROPFILES, HDROP};

/// Formato estándar de Windows para lista de archivos en el portapapeles (`CF_HDROP`).
const CF_HDROP_FORMAT: u32 = 15;

/// Número de secuencia del portapapeles de Windows (cambia en cada copia sin abrir el portapapeles).
pub fn get_clipboard_sequence_number() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

fn open_clipboard_with_retry() -> bool {
    for _ in 0..6 {
        if unsafe { OpenClipboard(None) }.is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    false
}

/// Lee las rutas de archivos actualmente copiadas en el portapapeles de Windows (`CF_HDROP`).
pub fn get_clipboard_files() -> Vec<PathBuf> {
    if unsafe { IsClipboardFormatAvailable(CF_HDROP_FORMAT) }.is_err() {
        return Vec::new();
    }
    if !open_clipboard_with_retry() {
        return Vec::new();
    }

    let mut result = Vec::new();
    unsafe {
        if let Ok(handle) = GetClipboardData(CF_HDROP_FORMAT) {
            let hdrop = HDROP(handle.0);
            let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
            for idx in 0..count {
                let len = DragQueryFileW(hdrop, idx, None);
                if len == 0 {
                    continue;
                }
                let mut buf = vec![0u16; (len as usize) + 1];
                let copied = DragQueryFileW(hdrop, idx, Some(&mut buf));
                if copied > 0 {
                    let s = String::from_utf16_lossy(&buf[..copied as usize]);
                    let p = PathBuf::from(s);
                    if p.is_file() {
                        result.push(p);
                    }
                }
            }
        }
        let _ = CloseClipboard();
    }
    result
}

/// Coloca uno o varios archivos en el portapapeles de Windows (`CF_HDROP`) para que el usuario
/// pueda pegarlos con `Ctrl+V` directamente en cualquier carpeta o en el Escritorio.
pub fn set_clipboard_files(paths: &[PathBuf]) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }

    // Construir lista UTF-16 terminada en doble nulo (`path1\0path2\0\0`).
    let mut wide_chars: Vec<u16> = Vec::new();
    for path in paths {
        let os: &OsStr = path.as_os_str();
        wide_chars.extend(os.encode_wide());
        wide_chars.push(0);
    }
    wide_chars.push(0);

    let header_bytes = size_of::<DROPFILES>();
    let payload_bytes = wide_chars.len() * size_of::<u16>();
    let total_bytes = header_bytes + payload_bytes;

    unsafe {
        let hglobal: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, total_bytes)
            .map_err(|e| format!("GlobalAlloc falló: {e}"))?;
        let ptr = GlobalLock(hglobal) as *mut u8;
        if ptr.is_null() {
            return Err("GlobalLock devolvió puntero nulo".to_string());
        }

        let drop_files = DROPFILES {
            pFiles: header_bytes as u32,
            pt: POINT { x: 0, y: 0 },
            fNC: BOOL(0),
            fWide: BOOL(1),
        };
        std::ptr::copy_nonoverlapping(
            (&drop_files as *const DROPFILES).cast::<u8>(),
            ptr,
            header_bytes,
        );
        std::ptr::copy_nonoverlapping(
            wide_chars.as_ptr().cast::<u8>(),
            ptr.add(header_bytes),
            payload_bytes,
        );
        let _ = GlobalUnlock(hglobal);

        if !open_clipboard_with_retry() {
            return Err("no se pudo abrir el portapapeles de Windows".to_string());
        }
        let _ = EmptyClipboard();
        let set_res = SetClipboardData(CF_HDROP_FORMAT, HANDLE(hglobal.0));
        let _ = CloseClipboard();

        set_res.map_err(|e| format!("SetClipboardData(CF_HDROP) falló: {e}"))?;
    }
    Ok(())
}
