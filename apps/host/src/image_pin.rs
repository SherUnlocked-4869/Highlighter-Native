//! An anonymous mapping only lives for this explicit transfer. The receiving
//! tray creates its own DIB, so the panel can release both the image and view.
use super::*;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::System::Memory::*;
pub(super) mod file;

pub(super) const REQUEST: u32 = WM_APP + 52;
pub(super) const EDIT_REQUEST: u32 = WM_APP + 105;
pub(super) const OCR_REQUEST: u32 = WM_APP + 144;
// A completion hint only. The home UI always reloads its own library.
pub const HISTORY_CHANGED: u32 = WM_APP + 130;
const PROPERTY: *const u16 = w!("Highlighter.Panel.ImagePin");
const EDIT_PROPERTY: *const u16 = w!("Highlighter.Home.HistoryEdit");
const HEADER: usize = 16;
const TAG: [u8; 8] = *b"HLPINBG1";
const EDIT_TAG: [u8; 8] = *b"HLEDIT03";

fn offset(edit: bool) -> usize {
    if edit {
        HEADER + gallery::IDENTITY
    } else {
        HEADER
    }
}

fn bytes(width: u32, height: u32, edit: bool) -> Option<usize> {
    let count = width.checked_mul(height)?;
    let limit = if edit { 33_554_432 } else { 9_000_000 };
    (width > 0 && height > 0 && count <= limit).then(|| offset(edit) + count as usize * 4)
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
    edit: bool,
}
impl ImagePin {
    pub fn prepare(w: u32, h: u32, pixels: &[u8]) -> Option<Self> {
        Self::prepare_for(w, h, pixels, None, &[])
    }
    pub fn prepare_edit(
        item: &gallery::Item,
        decode: impl Fn(&gallery::Item) -> Result<Vec<u8>, &'static str>,
    ) -> Result<(Self, bool), &'static str> {
        let input = gallery::EditInput::prepare(item, decode)?;
        let job = Self::prepare_for(
            input.width,
            input.height,
            &input.pixels,
            Some(input.identity),
            &input.layers,
        )
        .ok_or("无法准备编辑图片")?;
        Ok((job, input.degraded))
    }
    fn prepare_for(
        w: u32,
        h: u32,
        pixels: &[u8],
        identity: Option<[u8; gallery::IDENTITY]>,
        layers: &[u8],
    ) -> Option<Self> {
        let edit = identity.is_some();
        let len = bytes(w, h, edit)?;
        if pixels.len() != len - offset(edit) || layers.len() > gallery::MAX_LAYERS {
            return None;
        }
        let end = len;
        let len = end + layers.len();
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
            dst[..8].copy_from_slice(if edit { &EDIT_TAG } else { &TAG });
            dst[8..HEADER].copy_from_slice(&dimensions.to_le_bytes());
            if let Some(identity) = identity {
                dst[HEADER..offset(true)].copy_from_slice(&identity);
            }
            dst[offset(edit)..end].copy_from_slice(pixels);
            dst[end..].copy_from_slice(layers);
            Some(Self {
                mapping,
                dimensions,
                edit,
            })
        }
    }
    pub fn send(self, panel: HWND) -> bool {
        self.submit(panel, false)
    }
    pub fn translate_ocr(self, panel: HWND) -> bool {
        !self.edit && self.submit(panel, true)
    }
    fn submit(self, panel: HWND, ocr: bool) -> bool {
        unsafe {
            let host = FindWindowW(HOST, std::ptr::null());
            let (message, property) = if self.edit {
                (EDIT_REQUEST, EDIT_PROPERTY)
            } else if ocr {
                (OCR_REQUEST, PROPERTY)
            } else {
                (REQUEST, PROPERTY)
            };
            if host.is_null()
                || GetForegroundWindow() != panel
                || SetPropW(panel, property, self.mapping.as_raw_handle()) == 0
            {
                return false;
            }
            let mut result = 0;
            let sent = SendMessageTimeoutW(
                host,
                message,
                panel as usize,
                self.dimensions as isize,
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                if self.edit { 4000 } else { 1500 },
                &mut result,
            );
            RemovePropW(panel, property);
            sent != 0 && result == 1
        }
    }
}

pub(super) fn receive(host: HWND, panel: HWND, dimensions: usize, message: u32) -> bool {
    let edit = message == EDIT_REQUEST;
    let ocr = message == OCR_REQUEST;
    let (width, height) = ((dimensions >> 32) as u32, dimensions as u32);
    let Some(len) = bytes(width, height, edit) else {
        return false;
    };
    unsafe {
        let mut pid = 0;
        if panel.is_null()
            || GetForegroundWindow() != panel
            || GetWindowThreadProcessId(panel, &mut pid) == 0
            || !(if edit {
                home::owns(pid) && IsWindowVisible(panel) != 0 && IsIconic(panel) == 0
            } else if ocr {
                surface::split::owns_translation(pid)
                    && IsWindowVisible(panel) != 0
                    && IsIconic(panel) == 0
            } else {
                tools::owns_clipboard(pid)
                    || (home::owns(pid) && IsWindowVisible(panel) != 0 && IsIconic(panel) == 0)
            })
        {
            return false;
        }
        // Claim once. A delayed or repeated request has no active property.
        let mapping = RemovePropW(panel, if edit { EDIT_PROPERTY } else { PROPERTY });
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
        let tag = if edit { EDIT_TAG } else { TAG };
        if data[..8] != tag || data[8..HEADER] != dimensions.to_le_bytes() {
            return false;
        }
        if edit {
            let identity = &data[HEADER..offset(true)];
            let size =
                u32::from_le_bytes(identity[gallery::IDENTITY - 4..].try_into().unwrap()) as usize;
            if size > gallery::MAX_LAYERS {
                return false;
            }
            // The initial mapping covers exactly the checked pixel span.
            // Map the bounded extension only for editable revisions.
            let extended;
            let layers = if size != 0 {
                let Some(full) = View::map(&mapping, FILE_MAP_READ, len + size) else {
                    return false;
                };
                extended = full;
                std::slice::from_raw_parts(extended.0.Value.cast::<u8>().add(len), size)
            } else {
                &[]
            };
            let Some(document) = gallery::Edit::open(identity, layers, width, height, panel, pid)
            else {
                return false;
            };
            return surface::open_history(
                host,
                panel,
                pid,
                width as i32,
                height as i32,
                &data[offset(true)..],
                document,
                layers,
            );
        }
        surface::pin_image(
            host,
            panel,
            width as i32,
            height as i32,
            &data[HEADER..],
            ocr,
        )
    }
}
