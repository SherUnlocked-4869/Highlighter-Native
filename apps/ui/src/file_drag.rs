//! Native file drag source and checked clipboard output for local search.
mod copy;
use crate::clipboard::encode_file_list;
pub(crate) use copy::CopyTarget;
use std::{mem::ManuallyDrop, path::Path, ptr::null_mut};
use windows::{
    Win32::{
        Foundation::{
            DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, DV_E_FORMATETC,
            E_INVALIDARG, E_NOTIMPL, E_OUTOFMEMORY, GlobalFree, HGLOBAL, S_OK,
        },
        System::{
            Com::{
                DATADIR_GET, DVASPECT_CONTENT, FORMATETC, IAdviseSink, IDataObject, IDataObject_Impl,
                IEnumFORMATETC, IEnumSTATDATA, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
            },
            Memory::{GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock},
            Ole::{
                CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DoDragDrop, IDropSource, IDropSource_Impl,
                OleInitialize, OleUninitialize,
            },
            SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS},
        },
        UI::Shell::SHCreateStdEnumFmtEtc,
    },
    core::{BOOL, Error, HRESULT, Interface, Ref, Result as WinResult, implement},
};

#[implement(IDataObject, IDropSource)]
struct FileDrag {
    bytes: Vec<u8>,
}

struct Block(HGLOBAL);
impl Drop for Block {
    fn drop(&mut self) {
        unsafe {
            let _ = GlobalFree(Some(self.0));
        }
    }
}

fn hglobal_from_bytes(bytes: &[u8]) -> Option<Block> {
    use windows_sys::Win32::{
        Foundation::{GetLastError, SetLastError},
        System::Memory::GlobalUnlock,
    };
    let handle = unsafe { GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len()) }.ok()?;
    let block = Block(handle);
    let pointer = unsafe { GlobalLock(handle) };
    if pointer.is_null() {
        return None;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer.cast::<u8>(), bytes.len());
        SetLastError(0);
        if GlobalUnlock(handle.0) != 0 || GetLastError() != 0 {
            return None;
        }
    }
    Some(block)
}

impl IDataObject_Impl for FileDrag_Impl {
    fn GetData(&self, format: *const FORMATETC) -> WinResult<STGMEDIUM> {
        let Some(format) = (unsafe { format.as_ref() }) else {
            return Err(Error::from_hresult(E_INVALIDARG));
        };
        if format.cfFormat != CF_HDROP.0 || format.tymed & TYMED_HGLOBAL.0 as u32 == 0 {
            return Err(Error::from_hresult(DV_E_FORMATETC));
        }
        let block =
            hglobal_from_bytes(&self.bytes).ok_or_else(|| Error::from_hresult(E_OUTOFMEMORY))?;
        let handle = ManuallyDrop::new(block).0;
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
    if !existing_file(target) {
        return Err("只能拖动存在的文件");
    }
    drag_files(&[target.to_owned()]).map(|_| ())
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DropOutcome {
    Copied,
    Cancelled,
    Rejected,
}

fn outcome(result: HRESULT, effect: DROPEFFECT) -> Result<DropOutcome, &'static str> {
    if result == DRAGDROP_S_CANCEL {
        Ok(DropOutcome::Cancelled)
    } else if result == DRAGDROP_S_DROP && effect.0 & DROPEFFECT_COPY.0 != 0 {
        Ok(DropOutcome::Copied)
    } else if result.is_err() {
        Err("无法启动拖放")
    } else {
        Ok(DropOutcome::Rejected)
    }
}

pub(crate) fn drag_files(paths: &[String]) -> Result<DropOutcome, &'static str> {
    let bytes = encode_file_list(paths)?;
    unsafe {
        if OleInitialize(None).is_err() {
            return Err("无法启动拖放");
        }
        let object: IDataObject = FileDrag { bytes }.into();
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
        outcome(result, effect)
    }
}

#[test]
fn drag_cancel_and_unaccepted_drop_are_not_successful_copies() {
    assert_eq!(
        outcome(DRAGDROP_S_CANCEL, DROPEFFECT_COPY),
        Ok(DropOutcome::Cancelled)
    );
    assert_eq!(
        outcome(DRAGDROP_S_DROP, DROPEFFECT(0)),
        Ok(DropOutcome::Rejected)
    );
    assert_eq!(outcome(S_OK, DROPEFFECT_COPY), Ok(DropOutcome::Rejected));
    assert_eq!(
        outcome(DRAGDROP_S_DROP, DROPEFFECT_COPY),
        Ok(DropOutcome::Copied)
    );
    assert!(outcome(E_INVALIDARG, DROPEFFECT_COPY).is_err());
}

fn existing_file(target: &str) -> bool {
    let path = Path::new(target);
    !target.contains('\0') && target.trim() == target && path.is_absolute() && path.is_file()
}

#[test]
fn hdrop_layout_prefixes_utf16_paths() {
    let paths = [r"C:\示例 一.txt".to_owned(), r"D:\另一个📎.pdf".to_owned()];
    let bytes = encode_file_list(&paths).unwrap();
    assert_eq!(size_of::<windows::Win32::UI::Shell::DROPFILES>(), 20);
    assert_eq!(u32::from_le_bytes(bytes[0..4].try_into().unwrap()), 20);
    assert_eq!(u32::from_le_bytes(bytes[16..20].try_into().unwrap()), 1);
    let joined = format!("{}\0{}\0\0", paths[0], paths[1]);
    assert_eq!(
        &bytes[20..],
        joined
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>()
    );
    assert!(encode_file_list(&["\0".to_owned()]).is_err());
    assert!(encode_file_list(&["x".repeat(32_768)]).is_err());
}
