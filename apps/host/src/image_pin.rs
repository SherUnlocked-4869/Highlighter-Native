//! An anonymous mapping only lives for this explicit transfer. The receiving
//! tray creates its own DIB, so the panel can release both the image and view.
use super::*;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::System::Memory::*;
pub(super) mod file;

pub(super) const REQUEST: u32 = WM_APP + 52;
const PROPERTY: *const u16 = w!("Highlighter.Panel.ImagePin");
const HEADER: usize = 16;
const TAG: [u8; 8] = *b"HLPINBG1";

fn bytes(width: u32, height: u32) -> Option<usize> {
    let count = width.checked_mul(height)?;
    (width > 0 && height > 0 && count <= 9_000_000).then(|| HEADER + count as usize * 4)
}

struct View(MEMORY_MAPPED_VIEW_ADDRESS);
impl View {
    fn map(mapping: &OwnedHandle, access: u32, len: usize) -> Option<Self> {
        let address = unsafe { MapViewOfFile(mapping.as_raw_handle(), access, 0, 0, len) };
        (!address.Value.is_null()).then(|| Self(address))
    }
}
impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(self.0);
        }
    }
}

pub struct ImagePin {
    mapping: OwnedHandle,
    dimensions: usize,
}
impl ImagePin {
    pub fn prepare(w: u32, h: u32, pixels: &[u8]) -> Option<Self> {
        let len = bytes(w, h)?;
        if pixels.len() != len - HEADER {
            return None;
        }
        let dimensions = ((w as usize) << 32) | h as usize;
        unsafe {
            let handle = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                std::ptr::null(),
                PAGE_READWRITE,
                0,
                len as u32,
                std::ptr::null(),
            );
            if handle.is_null() {
                return None;
            }
            let mapping = OwnedHandle::from_raw_handle(handle);
            let view = View::map(&mapping, FILE_MAP_WRITE, len)?;
            let dst = std::slice::from_raw_parts_mut(view.0.Value.cast::<u8>(), len);
            dst[..8].copy_from_slice(&TAG);
            dst[8..HEADER].copy_from_slice(&dimensions.to_le_bytes());
            dst[HEADER..].copy_from_slice(pixels);
            Some(Self {
                mapping,
                dimensions,
            })
        }
    }
    pub fn send(self, panel: HWND) -> bool {
        unsafe {
            let host = FindWindowW(HOST, std::ptr::null());
            if host.is_null()
                || GetForegroundWindow() != panel
                || SetPropW(panel, PROPERTY, self.mapping.as_raw_handle()) == 0
            {
                return false;
            }
            let mut result = 0;
            let sent = SendMessageTimeoutW(
                host,
                REQUEST,
                panel as usize,
                self.dimensions as isize,
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                1500,
                &mut result,
            );
            RemovePropW(panel, PROPERTY);
            sent != 0 && result == 1
        }
    }
}

pub(super) fn receive(host: HWND, panel: HWND, dimensions: usize) -> bool {
    let (width, height) = ((dimensions >> 32) as u32, dimensions as u32);
    let Some(len) = bytes(width, height) else {
        return false;
    };
    unsafe {
        let mut pid = 0;
        if panel.is_null()
            || GetForegroundWindow() != panel
            || GetWindowThreadProcessId(panel, &mut pid) == 0
            || !tools::owns_clipboard(pid)
        {
            return false;
        }
        // Claim once. A delayed or repeated request has no active property.
        let mapping = RemovePropW(panel, PROPERTY);
        if mapping.is_null() {
            return false;
        }
        let process = OpenProcess(PROCESS_DUP_HANDLE, 0, pid);
        if process.is_null() {
            return false;
        }
        let process = OwnedHandle::from_raw_handle(process);
        let mut local = null_mut();
        if DuplicateHandle(
            process.as_raw_handle(),
            mapping,
            GetCurrentProcess(),
            &mut local,
            FILE_MAP_READ,
            0,
            0,
        ) == 0
        {
            return false;
        }
        let mapping = OwnedHandle::from_raw_handle(local);
        let Some(view) = View::map(&mapping, FILE_MAP_READ, len) else {
            return false;
        };
        let data = std::slice::from_raw_parts(view.0.Value.cast::<u8>(), len);
        if data[..8] != TAG || data[8..HEADER] != dimensions.to_le_bytes() {
            return false;
        }
        surface::pin_image(host, panel, width as i32, height as i32, &data[HEADER..])
    }
}
