//! ABI prefixes for the Globalization-gated methods of the locked windows
//! 0.62.2 bindings. Only enumerate installed OCR recognizers. No provisioning.
use std::{ffi::c_void, ptr::null_mut};
use windows::{
    Media::Ocr::{IOcrEngineStatics, OcrEngine},
    core::{HRESULT, HSTRING, IInspectable, IInspectable_Vtbl, Interface, Result, Type, factory},
};
type Raw = *mut c_void;
type Get = unsafe extern "system" fn(Raw, *mut Raw) -> HRESULT;
#[repr(C)]
struct Statics {
    base: IInspectable_Vtbl,
    max: usize,
    languages: Get,
    supported: usize,
    create: unsafe extern "system" fn(Raw, Raw, *mut Raw) -> HRESULT,
}
#[repr(C)]
struct Languages {
    base: IInspectable_Vtbl,
    at: unsafe extern "system" fn(Raw, u32, *mut Raw) -> HRESULT,
    size: unsafe extern "system" fn(Raw, *mut u32) -> HRESULT,
}
#[repr(C)]
struct Language {
    base: IInspectable_Vtbl,
    tag: Get,
}
#[repr(C)]
struct Engine {
    base: IInspectable_Vtbl,
    recognize: usize,
    language: Get,
}

unsafe fn table<T>(object: &impl Interface) -> &T {
    unsafe { &**object.as_raw().cast::<*const T>() }
}
unsafe fn tag(language: &IInspectable) -> Result<String> {
    let p = language.as_raw();
    unsafe {
        let mut s = null_mut();
        (table::<Language>(language).tag)(p, &mut s).ok()?;
        let name: HSTRING = std::mem::transmute::<Raw, HSTRING>(s);
        Ok(name.to_string())
    }
}

pub fn selected(engine: &OcrEngine) -> Result<String> {
    unsafe {
        let p = engine.as_raw();
        let mut out = null_mut();
        (table::<Engine>(engine).language)(p, &mut out).ok()?;
        tag(&Type::from_abi(out)?)
    }
}

pub fn installed() -> Result<Vec<(String, IInspectable)>> {
    unsafe {
        let factory = factory::<OcrEngine, IOcrEngineStatics>()?;
        let p = factory.as_raw();
        let mut v = null_mut();
        (table::<Statics>(&factory).languages)(p, &mut v).ok()?;
        let view: IInspectable = Type::from_abi(v)?;
        let v = view.as_raw();
        let mut size = 0;
        let methods = table::<Languages>(&view);
        (methods.size)(v, &mut size).ok()?;
        let mut result = vec![];
        for i in 0..size {
            let mut item = null_mut();
            (methods.at)(v, i, &mut item).ok()?;
            let lang: IInspectable = Type::from_abi(item)?;
            result.push((tag(&lang)?, lang));
        }
        Ok(result)
    }
}
pub fn create(lang: &IInspectable) -> Result<OcrEngine> {
    unsafe {
        let factory = factory::<OcrEngine, IOcrEngineStatics>()?;
        let p = factory.as_raw();
        let mut out = null_mut();
        (table::<Statics>(&factory).create)(p, lang.as_raw(), &mut out).ok()?;
        Type::from_abi(out)
    }
}
