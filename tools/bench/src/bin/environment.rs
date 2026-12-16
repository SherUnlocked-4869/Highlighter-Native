//! One-shot Win11 x64 benchmark context. No device IDs, account data or raw
//! key names in the output. Never changes modes, scaling or the power plan.
use platform_win::wide;
use serde_json::{Value, json};
use std::{
    io,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{ProcessStatus::*, Registry::*, Threading::*},
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    core::{GUID, w},
};

const VERSION: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
fn string(buf: &[u16]) -> String {
    let n = buf.iter().position(|v| *v == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n]).trim().to_owned()
}
fn read_string(path: &str, key: &str) -> Option<String> {
    let mut buf = [0u16; 256];
    let mut size = size_of_val(&buf) as u32;
    let err = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(path).as_ptr(),
            wide(key).as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    (err == ERROR_SUCCESS)
        .then(|| string(&buf))
        .filter(|s| !s.is_empty())
}
fn revision() -> Option<u32> {
    let mut rev = 0u32;
    let mut size = 4;
    let err = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(VERSION).as_ptr(),
            w!("UBR"),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut rev as *mut u32).cast(),
            &mut size,
        )
    };
    (err == ERROR_SUCCESS).then_some(rev)
}

// Only output canonical built-in labels. Custom scheme names and UUIDs stay local.
#[link(name = "powrprof")]
unsafe extern "system" {
    fn PowerGetActiveScheme(root: HKEY, guid: *mut *mut GUID) -> u32;
}
fn plan_name(g: GUID) -> &'static str {
    let id = (u128::from(g.data1) << 96)
        | (u128::from(g.data2) << 80)
        | (u128::from(g.data3) << 64)
        | u128::from(u64::from_be_bytes(g.data4));
    match id {
        0x381b4222_f694_41f0_9685_ff5bb260df2e => "balanced",
        0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c => "high_performance",
        0xa1841308_3541_4fab_bc81_f71556f20b4a => "power_saver",
        0xe9a42b02_d5df_448d_aa00_03f14749eb61 => "ultimate_performance",
        _ => "custom_or_unrecognized",
    }
}
fn power_scheme() -> Option<&'static str> {
    unsafe {
        let mut guid = null_mut();
        if PowerGetActiveScheme(null_mut(), &mut guid) != 0 || guid.is_null() {
            return None;
        }
        let plan = plan_name(*guid);
        LocalFree(guid.cast());
        Some(plan)
    }
}
fn physical_bytes() -> Option<usize> {
    let mut info = PERFORMANCE_INFORMATION::default();
    if unsafe { K32GetPerformanceInfo(&mut info, size_of_val(&info) as u32) } == 0 {
        return None;
    }
    info.PhysicalTotal.checked_mul(info.PageSize)
}
fn installed_bytes() -> Option<u64> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetPhysicallyInstalledSystemMemory(kib: *mut u64) -> i32;
    }
    let mut kib = 0;
    if unsafe { GetPhysicallyInstalledSystemMemory(&mut kib) } == 0 || kib == 0 {
        return None;
    }
    kib.checked_mul(1024)
}

// GetDpiForWindow accounts for the current per-monitor scale. A never-shown,
// non-activating STATIC at the monitor centre avoids changing any existing HWND.
fn effective_dpi(display: HMONITOR, r: RECT) -> Option<u32> {
    unsafe {
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!(""),
            WS_POPUP,
            r.left.midpoint(r.right),
            r.top.midpoint(r.bottom),
            2,
            2,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        if hwnd.is_null() {
            return None;
        }
        let correct =
            MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) == display && IsWindowVisible(hwnd) == 0;
        let dpi = GetDpiForWindow(hwnd);
        DestroyWindow(hwnd);
        (correct && dpi != 0).then_some(dpi)
    }
}
// windows-sys exposes the display API, but not DXGI COM interfaces. These
// prefixes follow dxgi.h. Never serialize the adapter LUID or device IDs.
mod dxgi {
    use super::*;
    use std::{collections::BTreeMap, ffi::c_void};
    type Raw = *mut c_void;
    #[repr(C)]
    struct Base {
        unknown: [usize; 2], // QueryInterface, AddRef
        release: unsafe extern "system" fn(Raw) -> u32,
        object: [usize; 4], // IDXGIObject methods
    }
    #[repr(C)]
    struct Factory {
        base: Base,
        adapters: unsafe extern "system" fn(Raw, u32, *mut Raw) -> i32,
    }
    #[repr(C)]
    struct Adapter {
        base: Base,
        outputs: unsafe extern "system" fn(Raw, u32, *mut Raw) -> i32,
        desc: unsafe extern "system" fn(Raw, *mut AdapterDesc) -> i32,
    }
    #[repr(C)]
    struct Output {
        base: Base,
        desc: unsafe extern "system" fn(Raw, *mut OutputDesc) -> i32,
    }
    #[repr(C)]
    struct AdapterDesc {
        name: [u16; 128],
        ids: [u32; 4],
        memory: [usize; 3],
        luid: LUID,
    }
    #[repr(C)]
    struct OutputDesc {
        name: [u16; 32],
        rect: RECT,
        attached: i32,
        rotation: i32,
        monitor: HMONITOR,
    }
    const _: () = assert!(size_of::<AdapterDesc>() == 304 && size_of::<OutputDesc>() == 96);
    #[link(name = "dxgi")]
    unsafe extern "system" {
        fn CreateDXGIFactory1(iid: *const GUID, factory: *mut Raw) -> i32;
    }
    struct Com(Raw);
    impl Com {
        unsafe fn table<T>(&self) -> &T {
            unsafe { &**self.0.cast::<*const T>() }
        }
    }
    impl Drop for Com {
        fn drop(&mut self) {
            unsafe {
                (self.table::<Base>().release)(self.0);
            }
        }
    }
    #[derive(Default)]
    pub struct Mapping {
        pub first: Option<String>,
        pub attached: BTreeMap<String, String>,
    }
    pub fn query() -> Mapping {
        const FACTORY1: GUID = GUID::from_u128(0x770aae78_f26f_4dba_a829_253c83d1b387);
        let mut mapping = Mapping::default();
        unsafe {
            let mut p = null_mut();
            if CreateDXGIFactory1(&FACTORY1, &mut p) < 0 || p.is_null() {
                return mapping;
            }
            let factory = Com(p);
            for i in 0.. {
                let mut a = null_mut();
                if (factory.table::<Factory>().adapters)(p, i, &mut a) < 0 || a.is_null() {
                    break;
                }
                let adapter = Com(a);
                let mut info: AdapterDesc = std::mem::zeroed();
                if (adapter.table::<Adapter>().desc)(a, &mut info) < 0 {
                    continue;
                }
                let name = string(&info.name);
                if i == 0 {
                    mapping.first = Some(name.clone());
                }
                for j in 0.. {
                    let mut o = null_mut();
                    if (adapter.table::<Adapter>().outputs)(a, j, &mut o) < 0 || o.is_null() {
                        break;
                    }
                    let output = Com(o);
                    let mut d: OutputDesc = std::mem::zeroed();
                    if (output.table::<Output>().desc)(o, &mut d) >= 0 && d.attached != 0 {
                        mapping.attached.insert(string(&d.name), name.clone());
                    }
                }
            }
        }
        mapping
    }
}

fn graphics(dxgi: &dxgi::Mapping) -> io::Result<(Vec<Value>, Vec<Value>)> {
    let mut adapters = Vec::new();
    let mut monitors = Vec::new();
    for index in 0.. {
        let mut adapter = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        if unsafe { EnumDisplayDevicesW(null(), index, &mut adapter, 0) } == 0 {
            break;
        }
        let name = string(&adapter.DeviceString);
        let path = string(&adapter.DeviceKey);
        let driver = path
            .strip_prefix(r"\Registry\Machine\")
            .and_then(|p| read_string(p, "DriverVersion"));
        let connected = adapter.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP != 0;
        let gpu = json!({"adapter":name,"driver":driver});
        if !adapters.contains(&gpu) {
            adapters.push(gpu);
        }
        if !connected {
            continue;
        }
        let mut mode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        if unsafe {
            EnumDisplaySettingsW(
                adapter.DeviceName.as_ptr(),
                ENUM_CURRENT_SETTINGS,
                &mut mode,
            )
        } == 0
        {
            return Err(io::Error::other("active display mode unavailable"));
        }
        let pos = unsafe { mode.Anonymous1.Anonymous2.dmPosition };
        let h = unsafe { MonitorFromPoint(POINT { x: pos.x, y: pos.y }, MONITOR_DEFAULTTONULL) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if h.is_null()
            || unsafe { GetMonitorInfoW(h, (&mut info as *mut MONITORINFOEXW).cast()) } == 0
            || string(&info.szDevice) != string(&adapter.DeviceName)
        {
            return Err(io::Error::other("monitor mapping changed or ambiguous"));
        }
        let r = info.monitorInfo.rcMonitor;
        if (pos.x, pos.y) != (r.left, r.top)
            || mode.dmPelsWidth != r.left.abs_diff(r.right)
            || mode.dmPelsHeight != r.top.abs_diff(r.bottom)
        {
            return Err(io::Error::other("inconsistent physical coordinates"));
        }
        let dpi = effective_dpi(h, r);
        let hz = (mode.dmDisplayFrequency > 1).then_some(mode.dmDisplayFrequency);
        monitors.push(json!({
            "primary":info.monitorInfo.dwFlags&MONITORINFOF_PRIMARY!=0,
            "rect_px":[r.left,r.top,r.right,r.bottom],
            "size_px":[mode.dmPelsWidth,mode.dmPelsHeight],
            "mode_hz":hz,"dpi":dpi,"scale_percent":dpi.map(|v|f64::from(v)*100./96.),
            "gdi_output_adapter":name,
            "dxgi_output_adapter":dxgi.attached.get(&string(&info.szDevice))
        }));
    }
    if monitors.is_empty() {
        return Err(io::Error::other("no active displays"));
    }
    Ok((adapters, monitors))
}

fn main() -> io::Result<()> {
    platform_win::initialize().map_err(io::Error::other)?;
    if unsafe {
        AreDpiAwarenessContextsEqual(
            GetThreadDpiAwarenessContext(),
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        )
    } == 0
    {
        return Err(io::Error::other(
            "physical display data requires per-monitor v2",
        ));
    }
    let dxgi = dxgi::query();
    let (adapters, monitors) = graphics(&dxgi)?;
    let record = json!({
        "os":{"family":"Windows 11 x64","edition":read_string(VERSION,"EditionID"),
            "version":read_string(VERSION,"DisplayVersion"), "build":read_string(VERSION,"CurrentBuildNumber"),"revision":revision()},
        "cpu":read_string(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0","ProcessorNameString"),
        "logical_processors":unsafe{GetActiveProcessorCount(ALL_PROCESSOR_GROUPS)},
        "os_physical_bytes":physical_bytes(),
        "installed_memory_bytes":installed_bytes(),
        "power_scheme":power_scheme(),
        "gdi_adapters":adapters, "displays":monitors,
        "dxgi_first_adapter":dxgi.first,
        "application_render_adapter":Value::Null
    });
    println!("{}", serde_json::to_string_pretty(&record)?);
    Ok(())
}

#[test]
fn suppress_custom_plan_identifiers() {
    assert_eq!(plan_name(GUID::from_u128(1)), "custom_or_unrecognized");
    assert_eq!(
        plan_name(GUID::from_u128(0x381b4222_f694_41f0_9685_ff5bb260df2e)),
        "balanced"
    );
}
#[test]
fn strings_stop_at_terminator() {
    assert_eq!(string(&[65, 0, 66]), "A");
}
