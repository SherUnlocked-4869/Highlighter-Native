//! Native file drag source and CF_HDROP clipboard helper for local search.
use std::{
    mem::ManuallyDrop,
    os::windows::ffi::OsStrExt,
    path::PathBuf,
    ptr::null_mut,
};
use windows::{
    Win32::{
        Foundation::{
            DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, DV_E_FORMATETC,
            E_INVALIDARG, E_NOTIMPL, E_OUTOFMEMORY, GlobalFree, HGLOBAL, POINT, S_OK,
        },
        System::{
            Com::{
                DATADIR_GET, DVASPECT_CONTENT, FORMATETC, IAdviseSink, IDataObject, IDataObject_Impl,
                IEnumFORMATETC, IEnumSTATDATA, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
            },
            Memory::{GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalUnlock},
            Ole::{
                CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DoDragDrop, IDropSource, IDropSource_Impl,
                OleInitialize, OleUninitialize,
            },
            SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS},
        },
        UI::Shell::{DROPFILES, SHCreateStdEnumFmtEtc},
    },
    core::{BOOL, Error, HRESULT, Interface, Ref, Result as WinResult, implement},
};

#[implement(IDataObject, IDropSource)]
struct FileDrag {
    path: Vec<u16>,
}

fn hdrop_bytes(path: &[u16]) -> Option<Vec<u8>> {
    if path.is_empty() || path.len() > 32_767 || path.contains(&0) {
        return None;
    }
    let drop = DROPFILES {
        pFiles: size_of::<DROPFILES>() as u32,
        pt: POINT::default(),
        fNC: BOOL(0),
        fWide: BOOL(1),
    };
    let mut bytes = Vec::with_capacity(size_of::<DROPFILES>() + (path.len() + 2) * 2);
    bytes.extend_from_slice(unsafe {
        std::slice::from_raw_parts((&drop as *const DROPFILES).cast::<u8>(), size_of::<DROPFILES>())
    });
    for unit in path {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes.extend_from_slice(&[0, 0, 0, 0]);
    Some(bytes)
}

fn hglobal_from_bytes(bytes: &[u8]) -> Option<HGLOBAL> {
    let handle = unsafe { GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len()) }.ok()?;
    let pointer = unsafe { GlobalLock(handle) };
    if pointer.is_null() {
        unsafe { let _ = GlobalFree(Some(handle)); }
        return None;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(handle);
    }
    Some(handle)
}

impl IDataObject_Impl for FileDrag_Impl {
    fn GetData(&self, format: *const FORMATETC) -> WinResult<STGMEDIUM> {
        let Some(format) = (unsafe { format.as_ref() }) else {
            return Err(Error::from_hresult(E_INVALIDARG));
        };
        if format.cfFormat != CF_HDROP.0 || format.tymed & TYMED_HGLOBAL.0 as u32 == 0 {
            return Err(Error::from_hresult(DV_E_FORMATETC));
        }
        let bytes = hdrop_bytes(&self.path).ok_or_else(|| Error::from_hresult(E_OUTOFMEMORY))?;
        let handle = hglobal_from_bytes(&bytes).ok_or_else(|| Error::from_hresult(E_OUTOFMEMORY))?;
        Ok(STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: handle },
            pUnkForRelease: ManuallyDrop::new(None),
        })
    }

    fn GetDataHere(&self, _format: *const FORMATETC, _medium: *mut STGMEDIUM) -> WinResult<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn QueryGetData(&self, format: *const FORMATETC) -> HRESULT {
        let Some(format) = (unsafe { format.as_ref() }) else {
            return E_INVALIDARG;
        };
        if format.cfFormat == CF_HDROP.0 && format.tymed & TYMED_HGLOBAL.0 as u32 != 0 {
            S_OK
        } else {
            DV_E_FORMATETC
        }
    }

    fn GetCanonicalFormatEtc(
        &self,
        _input: *const FORMATETC,
        _output: *mut FORMATETC,
    ) -> HRESULT {
        E_NOTIMPL
    }

    fn SetData(
        &self,
        _format: *const FORMATETC,
        _medium: *const STGMEDIUM,
        _release: BOOL,
    ) -> WinResult<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn EnumFormatEtc(&self, direction: u32) -> WinResult<IEnumFORMATETC> {
        if direction != DATADIR_GET.0 as u32 {
            return Err(Error::from_hresult(E_NOTIMPL));
        }
        let format = FORMATETC {
            cfFormat: CF_HDROP.0,
            ptd: null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        unsafe { SHCreateStdEnumFmtEtc(&[format]) }
    }

    fn DAdvise(
        &self,
        _format: *const FORMATETC,
        _advf: u32,
        _sink: Ref<IAdviseSink>,
    ) -> WinResult<u32> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn DUnadvise(&self, _connection: u32) -> WinResult<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn EnumDAdvise(&self) -> WinResult<IEnumSTATDATA> {
        Err(Error::from_hresult(E_NOTIMPL))
    }
}

impl IDropSource_Impl for FileDrag_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() {
            DRAGDROP_S_CANCEL
        } else if keys.0 & MK_LBUTTON.0 == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }

    fn GiveFeedback(&self, _effect: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Start an OLE copy drag for one existing file. Call on the UI thread;
/// directories and missing paths are rejected so the wrong item is never dragged.
pub fn drag_file(target: &str) -> Result<(), &'static str> {
    let path = PathBuf::from(target.trim());
    if target.contains('\0') || !path.is_absolute() || !path.is_file() {
        return Err("只能拖动存在的文件");
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.is_empty() || wide.len() > 32_767 {
        return Err("只能拖动存在的文件");
    }
    unsafe {
        if OleInitialize(None).is_err() {
            return Err("无法启动拖放");
        }
        let object: IDataObject = FileDrag { path: wide }.into();
        let source: IDropSource = match object.cast() {
            Ok(source) => source,
            Err(_) => {
                OleUninitialize();
                return Err("无法启动拖放");
            }
        };
        let mut effect = DROPEFFECT(0);
        let result = DoDragDrop(&object, &source, DROPEFFECT_COPY, &mut effect);
        drop(source);
        drop(object);
        OleUninitialize();
        result.ok().map_err(|_| "无法启动拖放")
    }
}

/// Put one existing file on the clipboard as CF_HDROP for pasting into Explorer.
pub fn copy_file_to_clipboard(target: &str) -> Result<(), &'static str> {
    use windows_sys::Win32::{
        Foundation::{GlobalFree, HANDLE},
        System::{
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            Memory::{GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalUnlock},
        },
    };
    let path = PathBuf::from(target.trim());
    if target.contains('\0') || !path.is_absolute() || !path.is_file() {
        return Err("只能复制存在的文件");
    }
    let units: Vec<u16> = path.as_os_str().encode_wide().collect();
    if units.is_empty() || units.len() > 32_767 || units.contains(&0) {
        return Err("只能复制存在的文件");
    }
    let mut bytes = vec![0u8; 20];
    bytes[..4].copy_from_slice(&20u32.to_le_bytes());
    bytes[16..20].copy_from_slice(&1u32.to_le_bytes());
    for unit in units {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes.extend_from_slice(&[0, 0, 0, 0]);
    unsafe {
        let handle = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len());
        if handle.is_null() {
            return Err("无法准备复制内容");
        }
        let pointer = GlobalLock(handle);
        if pointer.is_null() {
            GlobalFree(handle);
            return Err("无法准备复制内容");
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer.cast::<u8>(), bytes.len());
        GlobalUnlock(handle);
        if OpenClipboard(null_mut()) == 0 {
            GlobalFree(handle);
            return Err("剪贴板忙，请稍后再试");
        }
        if EmptyClipboard() == 0 {
            CloseClipboard();
            GlobalFree(handle);
            return Err("无法清空剪贴板");
        }
        if SetClipboardData(15, handle as HANDLE).is_null() {
            CloseClipboard();
            GlobalFree(handle);
            return Err("无法复制文件");
        }
        CloseClipboard();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hdrop_layout_prefixes_utf16_paths() {
        let path: Vec<u16> = "C:\\示例.txt".encode_utf16().collect();
        let bytes = hdrop_bytes(&path).unwrap();
        assert_eq!(size_of::<DROPFILES>(), 20);
        assert_eq!(u32::from_le_bytes(bytes[0..4].try_into().unwrap()), 20);
        assert_eq!(u32::from_le_bytes(bytes[16..20].try_into().unwrap()), 1);
        assert_eq!(bytes.len(), 20 + (path.len() + 2) * 2);
        assert_eq!(&bytes[bytes.len() - 4..], &[0, 0, 0, 0]);
        assert!(hdrop_bytes(&[0]).is_none());
    }
}
