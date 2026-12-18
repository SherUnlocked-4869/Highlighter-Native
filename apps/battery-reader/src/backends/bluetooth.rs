//! Windows-connected Classic Bluetooth and BLE / GATT devices whose battery is exposed via PnP.
use super::*;
use crate::win32::{
    FreeLibrary, GetProcAddress, Handle, SetupDiEnumDeviceInfo, SetupDiGetDeviceRegistryPropertyW,
    SpDevInfoData,
};
use std::{
    collections::{BTreeSet, HashMap},
    ffi::c_void,
    fmt::Write as _,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use winapi::shared::guiddef::GUID;

const ERROR_NO_MORE_ITEMS: u32 = 259;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const DIGCF_PRESENT: u32 = 0x0000_0002;
const DIGCF_ALLCLASSES: u32 = 0x0000_0004;
const DIGCF_DEVICEINTERFACE: u32 = 0x0000_0010;
const DEVPROP_TYPE_BYTE: u32 = 3;
const DEVPROP_TYPE_UINT32: u32 = 7;
const DEVPROP_TYPE_GUID: u32 = 13;
const DEVPROP_TYPE_BOOLEAN: u32 = 17;
const DEVPROP_TYPE_STRING: u32 = 18;
const SPDRP_DEVICEDESC: u32 = 0;
const SPDRP_FRIENDLYNAME: u32 = 12;
const BLUETOOTH_MAX_NAME_SIZE: usize = 248;
const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
const BT_SIG_BASE_UUID_TAIL: &str = "00805F9B34FB";
const RO_INIT_MULTITHREADED: i32 = 1;
const S_OK: i32 = 0;
const S_FALSE: i32 = 1;
const RPC_E_CHANGED_MODE: i32 = -2147417850; // 0x80010106

#[repr(C)]
#[derive(Clone, Copy)]
struct DevPropKey {
    fmtid: GUID,
    pid: u32,
}

const BATTERY: DevPropKey = DevPropKey {
    fmtid: GUID {
        Data1: 0x104e_a319,
        Data2: 0x6ee2,
        Data3: 0x4701,
        Data4: [0xbd, 0x47, 0x8d, 0xdb, 0xf4, 0x25, 0xbb, 0xe5],
    },
    pid: 2,
};

// System.Devices.BatteryLife. MagicTrackpad2ForWindows v2.3 publishes this
// alongside the Bluetooth battery property on its physical device node.
const BATTERY_LIFE: DevPropKey = DevPropKey {
    fmtid: GUID {
        Data1: 0x49cd_1f76,
        Data2: 0x5626,
        Data3: 0x4b17,
        Data4: [0xa4, 0xe8, 0x18, 0xb4, 0xaa, 0x1a, 0x22, 0x13],
    },
    pid: 10,
};

const ADDRESS: DevPropKey = DevPropKey {
    fmtid: GUID {
        Data1: 0x2bd6_7d8b,
        Data2: 0x8beb,
        Data3: 0x48d5,
        Data4: [0x87, 0xe0, 0x6c, 0xda, 0x34, 0x28, 0x04, 0x0a],
    },
    pid: 1,
};

const CONTAINER: DevPropKey = DevPropKey {
    fmtid: GUID {
        Data1: 0x8c7e_d206,
        Data2: 0x3f8a,
        Data3: 0x4827,
        Data4: [0xb3, 0xab, 0xae, 0x9e, 0x1f, 0xae, 0xfc, 0x6c],
    },
    pid: 2,
};

/// `DEVPKEY_Aep_IsConnected` — Windows PnP 连接状态属性，用于辅助判断纯 BLE 节点是否在线。
const AEP_IS_CONNECTED: DevPropKey = DevPropKey {
    fmtid: GUID {
        Data1: 0x83da_6326,
        Data2: 0x97a6,
        Data3: 0x4088,
        Data4: [0x94, 0x53, 0xa1, 0x92, 0x3f, 0x57, 0x3b, 0x29],
    },
    pid: 15,
};

/// `DEVPKEY_Bluetooth_ClassOfDevice` — 蓝牙设备类别，用于推断鼠标/键盘/耳机/手柄。
const CLASS_OF_DEVICE: DevPropKey = DevPropKey {
    fmtid: GUID {
        Data1: 0x2bd6_7d8b,
        Data2: 0x8beb,
        Data3: 0x48d5,
        Data4: [0x87, 0xe0, 0x6c, 0xda, 0x34, 0x28, 0x04, 0x0a],
    },
    pid: 10,
};

const IID_IASYNC_INFO: GUID = GUID {
    Data1: 0x0000_0036,
    Data2: 0x0000,
    Data3: 0x0000,
    Data4: [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

const IID_IBLUETOOTH_DEVICE_STATICS: GUID = GUID {
    Data1: 0x0991_df51,
    Data2: 0x57db,
    Data3: 0x4725,
    Data4: [0xbb, 0xd7, 0x84, 0xf6, 0x43, 0x27, 0xec, 0x2c],
};

const IID_IBLUETOOTH_LE_DEVICE_STATICS: GUID = GUID {
    Data1: 0xc8cf_1a19,
    Data2: 0xf0b6,
    Data3: 0x4bf0,
    Data4: [0x86, 0x89, 0x41, 0x30, 0x3d, 0xe2, 0xd9, 0xf4],
};

const HID_DEVICE_INTERFACE: crate::win32::Guid = crate::win32::Guid {
    data1: 0x4d1e_55b2,
    data2: 0xf16f,
    data3: 0x11cf,
    data4: [0x88, 0xcb, 0x00, 0x11, 0x11, 0x00, 0x00, 0x30],
};

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct BluetoothSearchParams {
    dw_size: u32,
    return_authenticated: i32,
    return_remembered: i32,
    return_unknown: i32,
    return_connected: i32,
    issue_inquiry: i32,
    timeout_multiplier: u8,
    radio: Handle,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

#[repr(C)]
struct BluetoothDeviceInfo {
    dw_size: u32,
    address: u64,
    class_of_device: u32,
    connected: i32,
    remembered: i32,
    authenticated: i32,
    last_seen: SystemTime,
    last_used: SystemTime,
    name: [u16; BLUETOOTH_MAX_NAME_SIZE],
}

type FindFirst =
    unsafe extern "system" fn(*const BluetoothSearchParams, *mut BluetoothDeviceInfo) -> Handle;
type FindNext = unsafe extern "system" fn(Handle, *mut BluetoothDeviceInfo) -> i32;
type FindClose = unsafe extern "system" fn(Handle) -> i32;

struct BluetoothApi {
    first: FindFirst,
    next: FindNext,
    close: FindClose,
}

impl BluetoothApi {
    fn load() -> Result<&'static Self, String> {
        static API: OnceLock<Result<BluetoothApi, String>> = OnceLock::new();
        API.get_or_init(|| unsafe {
            for library in ["bthprops.cpl", "irprops.cpl"] {
                let module = LoadLibraryExW(
                    crate::win32::to_wide(library).as_ptr(),
                    core::ptr::null_mut(),
                    LOAD_LIBRARY_SEARCH_SYSTEM32,
                );
                if module.is_null() {
                    continue;
                }
                let first = GetProcAddress(module, c"BluetoothFindFirstDevice".as_ptr().cast());
                let next = GetProcAddress(module, c"BluetoothFindNextDevice".as_ptr().cast());
                let close = GetProcAddress(module, c"BluetoothFindDeviceClose".as_ptr().cast());
                if first.is_null() || next.is_null() || close.is_null() {
                    FreeLibrary(module);
                    continue;
                }
                return Ok(BluetoothApi {
                    first: core::mem::transmute::<*mut c_void, FindFirst>(first),
                    next: core::mem::transmute::<*mut c_void, FindNext>(next),
                    close: core::mem::transmute::<*mut c_void, FindClose>(close),
                });
            }
            Err("Windows Bluetooth API is unavailable".into())
        })
        .as_ref()
        .map_err(Clone::clone)
    }
}

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(name: *const u16, file: Handle, flags: u32) -> Handle;
}

#[link(name = "setupapi")]
extern "system" {
    fn SetupDiGetDeviceInstanceIdW(
        device_set: Handle,
        device: *const SpDevInfoData,
        instance: *mut u16,
        size: u32,
        required: *mut u32,
    ) -> i32;
    fn SetupDiGetDevicePropertyW(
        device_set: Handle,
        device: *const SpDevInfoData,
        key: *const DevPropKey,
        kind: *mut u32,
        buffer: *mut u8,
        size: u32,
        required: *mut u32,
        flags: u32,
    ) -> i32;
}

#[repr(C)]
struct HStringHeader {
    reserved: [u8; 24],
}

type RoInitFn = unsafe extern "system" fn(i32) -> i32;
type RoUninitFn = unsafe extern "system" fn();
type RoGetFactoryFn = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32;
type WinStrRefFn =
    unsafe extern "system" fn(*const u16, u32, *mut HStringHeader, *mut *mut c_void) -> i32;

struct WinRtBtApi {
    ro_init: RoInitFn,
    ro_uninit: RoUninitFn,
    ro_factory: RoGetFactoryFn,
    win_str_ref: WinStrRefFn,
}

impl WinRtBtApi {
    fn load() -> Option<&'static Self> {
        static API: OnceLock<Option<WinRtBtApi>> = OnceLock::new();
        API.get_or_init(|| unsafe {
            let module = LoadLibraryExW(
                crate::win32::to_wide("combase.dll").as_ptr(),
                core::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if module.is_null() {
                return None;
            }
            let ro_init = GetProcAddress(module, c"RoInitialize".as_ptr().cast());
            let ro_uninit = GetProcAddress(module, c"RoUninitialize".as_ptr().cast());
            let ro_factory = GetProcAddress(module, c"RoGetActivationFactory".as_ptr().cast());
            let win_str_ref =
                GetProcAddress(module, c"WindowsCreateStringReference".as_ptr().cast());
            if ro_init.is_null()
                || ro_uninit.is_null()
                || ro_factory.is_null()
                || win_str_ref.is_null()
            {
                FreeLibrary(module);
                return None;
            }
            Some(WinRtBtApi {
                ro_init: core::mem::transmute::<*mut c_void, RoInitFn>(ro_init),
                ro_uninit: core::mem::transmute::<*mut c_void, RoUninitFn>(ro_uninit),
                ro_factory: core::mem::transmute::<*mut c_void, RoGetFactoryFn>(ro_factory),
                win_str_ref: core::mem::transmute::<*mut c_void, WinStrRefFn>(win_str_ref),
            })
        })
        .as_ref()
    }
}

#[inline]
unsafe fn com_vtable(obj: *mut c_void) -> *const *const c_void {
    *(obj as *const *const *const c_void)
}

#[inline]
unsafe fn com_release(obj: *mut c_void) {
    if obj.is_null() {
        return;
    }
    let release: unsafe extern "system" fn(*mut c_void) -> u32 =
        core::mem::transmute(*com_vtable(obj).add(2));
    let _ = release(obj);
}

/// 按 48 位 MAC 地址直接查询 WinRT `BluetoothLEDevice` 或 `BluetoothDevice` 的连接状态。
/// 仅查询缓存/内核状态，不发起蓝牙空中扫描，且只调用 `Release` 而不调用 `Close` 以免断开设备。
fn winrt_connection_status(address: u64, is_ble: bool) -> Option<bool> {
    if address == 0 {
        return None;
    }
    let api = WinRtBtApi::load()?;
    let hr_ro = unsafe { (api.ro_init)(RO_INIT_MULTITHREADED) };
    let need_uninit = hr_ro == S_OK || hr_ro == S_FALSE;
    if hr_ro < 0 && hr_ro != RPC_E_CHANGED_MODE {
        return None;
    }

    let result = (|| unsafe {
        let class_name = if is_ble {
            "Windows.Devices.Bluetooth.BluetoothLEDevice"
        } else {
            "Windows.Devices.Bluetooth.BluetoothDevice"
        };
        let wide = crate::win32::to_wide(class_name);
        let mut header = HStringHeader { reserved: [0; 24] };
        let mut hstr: *mut c_void = core::ptr::null_mut();
        if (api.win_str_ref)(
            wide.as_ptr(),
            (wide.len() - 1) as u32,
            &mut header,
            &mut hstr,
        ) < 0
        {
            return None;
        }
        let iid = if is_ble {
            &IID_IBLUETOOTH_LE_DEVICE_STATICS
        } else {
            &IID_IBLUETOOTH_DEVICE_STATICS
        };
        let mut factory: *mut c_void = core::ptr::null_mut();
        if (api.ro_factory)(hstr, iid, &mut factory) < 0 || factory.is_null() {
            return None;
        }

        // IBluetoothLEDeviceStatics::FromBluetoothAddressAsync 在槽位 7；
        // IBluetoothDeviceStatics::FromBluetoothAddressAsync 在槽位 8。
        let from_addr_slot = if is_ble { 7 } else { 8 };
        let from_addr: unsafe extern "system" fn(*mut c_void, u64, *mut *mut c_void) -> i32 =
            core::mem::transmute(*com_vtable(factory).add(from_addr_slot));
        let mut op: *mut c_void = core::ptr::null_mut();
        let hr_op = from_addr(factory, address, &mut op);
        com_release(factory);
        if hr_op < 0 || op.is_null() {
            return None;
        }

        let qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32 =
            core::mem::transmute(*com_vtable(op).add(0));
        let mut async_info: *mut c_void = core::ptr::null_mut();
        let mut connected = None;
        if qi(op, &IID_IASYNC_INFO, &mut async_info) >= 0 && !async_info.is_null() {
            let get_status: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 =
                core::mem::transmute(*com_vtable(async_info).add(7));
            let mut status = 0i32;
            for _ in 0..100 {
                if get_status(async_info, &mut status) < 0 || status != 0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            if status == 1 {
                let get_results: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
                    core::mem::transmute(*com_vtable(op).add(8));
                let mut dev: *mut c_void = core::ptr::null_mut();
                if get_results(op, &mut dev) >= 0 && !dev.is_null() {
                    // IBluetoothLEDevice::get_ConnectionStatus 在槽位 9；
                    // IBluetoothDevice::get_ConnectionStatus 在槽位 12。
                    let conn_slot = if is_ble { 9 } else { 12 };
                    let get_conn: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 =
                        core::mem::transmute(*com_vtable(dev).add(conn_slot));
                    let mut conn_val = -1i32;
                    if get_conn(dev, &mut conn_val) >= 0 {
                        connected = Some(conn_val == 1);
                    }
                    com_release(dev);
                }
            }
            if status == 0 {
                let cancel: unsafe extern "system" fn(*mut c_void) -> i32 =
                    core::mem::transmute(*com_vtable(async_info).add(9));
                let _ = cancel(async_info);
            } else {
                let close: unsafe extern "system" fn(*mut c_void) -> i32 =
                    core::mem::transmute(*com_vtable(async_info).add(10));
                let _ = close(async_info);
            }
            com_release(async_info);
        }
        com_release(op);
        connected
    })();

    if need_uninit {
        unsafe { (api.ro_uninit)() };
    }
    result
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Candidate {
    address: String,
    name: String,
    class_of_device: u32,
    audio_hint: bool,
}

fn valid_bluetooth_mac(value: &str) -> bool {
    value.len() == 12
        && value.bytes().all(|b| b.is_ascii_hexdigit())
        && value.bytes().any(|b| b != b'0')
        && !value.eq_ignore_ascii_case(BT_SIG_BASE_UUID_TAIL)
}

fn normalize_address(value: &str) -> Option<String> {
    let address: String = value.chars().filter(char::is_ascii_hexdigit).collect();
    let upper = address.to_ascii_uppercase();
    valid_bluetooth_mac(&upper).then_some(upper)
}

fn first_hex_run(value: &str, minimum: usize) -> Option<String> {
    let mut run = String::new();
    for character in value.chars().chain(std::iter::once('\0')) {
        if character.is_ascii_hexdigit() {
            run.push(character);
        } else {
            if run.len() >= minimum {
                let candidate = run[..minimum].to_ascii_uppercase();
                if valid_bluetooth_mac(&candidate) {
                    return Some(candidate);
                }
            }
            run.clear();
        }
    }
    None
}

fn address_from_id(id: &str) -> Option<String> {
    let upper = id.to_ascii_uppercase();
    if let Some((_, suffix)) = upper.rsplit_once("DEV_") {
        if let Some(address) = first_hex_run(suffix, 12) {
            return Some(address);
        }
    }
    // 兼容 BTHLEDEVICE\..._<MAC>\... 以及经典蓝牙 HFP 服务节点 BTHENUM\...&<MAC>_C00000000。
    let bytes = upper.as_bytes();
    let mut best: Option<String> = None;
    for (idx, &ch) in bytes.iter().enumerate() {
        if (ch == b'_' || ch == b'&') && idx + 13 <= bytes.len() {
            let slice = &upper[idx + 1..idx + 13];
            let after = bytes.get(idx + 13).copied();
            let bounded = matches!(after, None | Some(b'\\' | b'&' | b'_'));
            if bounded && valid_bluetooth_mac(slice) {
                best = Some(slice.to_string());
            }
        }
    }
    if best.is_some() {
        return best;
    }
    let tail = upper.rsplit(['-', '#', '\\']).next().unwrap_or(&upper);
    normalize_address(tail).or_else(|| first_hex_run(tail, 12))
}

fn parse_address_u64(address: &str) -> Option<u64> {
    valid_bluetooth_mac(address)
        .then(|| u64::from_str_radix(address, 16).ok())
        .flatten()
}

fn clean_device_name(raw: &str) -> String {
    let mut name = raw.trim().to_string();
    for suffix in [" Hands-Free AG Audio", " Hands-Free", " 免提音频", " 免提"] {
        if name.len() >= suffix.len() {
            let split = name.len() - suffix.len();
            if name.is_char_boundary(split) && name[split..].eq_ignore_ascii_case(suffix) {
                name.truncate(split);
                name = name.trim_end().to_string();
            }
        }
    }
    name
}

fn is_bluetooth_instance_id(upper_id: &str) -> bool {
    upper_id.starts_with("BTHENUM\\")
        || upper_id.starts_with("BTHLE\\")
        || upper_id.starts_with("BTHLEDEVICE\\")
}

// A filter can publish the battery on a HID child whose VID and container
// differ from the original Bluetooth device. Follow only its actual HID
// ancestry, stopping at the first Bluetooth node or any other transport.
fn ancestor_bluetooth_address_with(
    mut instance: u32,
    mut device_id: impl FnMut(u32) -> Option<String>,
    mut parent: impl FnMut(u32) -> Option<u32>,
) -> Option<String> {
    let mut visited = BTreeSet::new();
    for _ in 0..16 {
        if !visited.insert(instance) {
            return None;
        }
        let id = device_id(instance)?.to_ascii_uppercase();
        if is_bluetooth_instance_id(&id) {
            return address_from_id(&id);
        }
        if !id.starts_with("HID\\") {
            return None;
        }
        instance = parent(instance)?;
    }
    None
}

fn ancestor_bluetooth_address(instance: u32) -> Option<String> {
    use winapi::um::cfgmgr32::{CM_Get_Device_IDW, CM_Get_Parent, CR_SUCCESS, MAX_DEVICE_ID_LEN};
    ancestor_bluetooth_address_with(
        instance,
        |instance| {
            let mut buffer = [0u16; MAX_DEVICE_ID_LEN];
            if unsafe { CM_Get_Device_IDW(instance, buffer.as_mut_ptr(), buffer.len() as u32, 0) }
                != CR_SUCCESS
            {
                return None;
            }
            let end = buffer.iter().position(|&unit| unit == 0)?;
            String::from_utf16(&buffer[..end]).ok()
        },
        |instance| {
            let mut parent = 0;
            (unsafe { CM_Get_Parent(&mut parent, instance, 0) } == CR_SUCCESS).then_some(parent)
        },
    )
}

fn is_live_ble_connected(
    winrt_conn: Option<bool>,
    classic_conn: Option<bool>,
    pnp_conn: Option<bool>,
) -> bool {
    if winrt_conn == Some(true) || classic_conn == Some(true) {
        return true;
    }
    if winrt_conn == Some(false) {
        return false;
    }
    if classic_conn == Some(false) {
        return pnp_conn == Some(true);
    }
    pnp_conn == Some(true)
}

fn connected_devices() -> Result<Vec<Candidate>, String> {
    let api = BluetoothApi::load()?;
    let search = BluetoothSearchParams {
        dw_size: core::mem::size_of::<BluetoothSearchParams>() as u32,
        return_authenticated: 1,
        return_remembered: 1,
        return_connected: 1,
        timeout_multiplier: 1,
        ..Default::default()
    };
    let mut info: BluetoothDeviceInfo = unsafe { core::mem::zeroed() };
    info.dw_size = core::mem::size_of::<BluetoothDeviceInfo>() as u32;
    let find = unsafe { (api.first)(&search, &mut info) };
    if find.is_null() || find == INVALID_HANDLE_VALUE {
        let error = crate::win32::last_error();
        if error == ERROR_NO_MORE_ITEMS {
            return Ok(Vec::new());
        }
        return Err(format!("BluetoothFindFirstDevice failed: {error}"));
    }
    let mut out = Vec::new();
    let mut enumeration_error = None;
    loop {
        if info.connected != 0 {
            let address = format!("{:012X}", info.address & 0x0000_ffff_ffff_ffff);
            let end = info
                .name
                .iter()
                .position(|value| *value == 0)
                .unwrap_or(info.name.len());
            let name = String::from_utf16_lossy(&info.name[..end])
                .trim()
                .to_string();
            if !name.is_empty()
                && !out
                    .iter()
                    .any(|device: &Candidate| device.address == address)
            {
                out.push(Candidate {
                    address,
                    name,
                    class_of_device: info.class_of_device,
                    audio_hint: false,
                });
            }
        }
        info = unsafe { core::mem::zeroed() };
        info.dw_size = core::mem::size_of::<BluetoothDeviceInfo>() as u32;
        if unsafe { (api.next)(find, &mut info) } == 0 {
            let error = crate::win32::last_error();
            if error != ERROR_NO_MORE_ITEMS {
                enumeration_error = Some(format!("BluetoothFindNextDevice failed: {error}"));
            }
            break;
        }
    }
    unsafe {
        let _ = (api.close)(find);
    }
    if let Some(error) = enumeration_error {
        return Err(error);
    }
    out.sort_by(|a, b| a.address.cmp(&b.address));
    Ok(out)
}

struct DeviceSet(Handle);

impl Drop for DeviceSet {
    fn drop(&mut self) {
        unsafe {
            let _ = crate::win32::SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}

fn property(set: Handle, device: &SpDevInfoData, key: &DevPropKey) -> Option<(u32, Vec<u8>)> {
    let mut kind = 0u32;
    let mut required = 0u32;
    unsafe {
        let _ = SetupDiGetDevicePropertyW(
            set,
            device,
            key,
            &mut kind,
            core::ptr::null_mut(),
            0,
            &mut required,
            0,
        );
    }
    if crate::win32::last_error() != ERROR_INSUFFICIENT_BUFFER || required == 0 {
        return None;
    }
    let mut bytes = vec![0u8; required as usize];
    let ok = unsafe {
        SetupDiGetDevicePropertyW(
            set,
            device,
            key,
            &mut kind,
            bytes.as_mut_ptr(),
            required,
            &mut required,
            0,
        )
    };
    if ok == 0 {
        return None;
    }
    bytes.truncate(required as usize);
    Some((kind, bytes))
}

fn guid_text(bytes: &[u8]) -> Option<String> {
    let bytes: [u8; 16] = bytes.try_into().ok()?;
    Some(format!(
        "{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
        u32::from_ne_bytes(bytes[0..4].try_into().ok()?),
        u16::from_ne_bytes(bytes[4..6].try_into().ok()?),
        u16::from_ne_bytes(bytes[6..8].try_into().ok()?),
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15],
    ))
}

fn container_property(set: Handle, device: &SpDevInfoData) -> Option<String> {
    let (kind, bytes) = property(set, device, &CONTAINER)?;
    decode_container(kind, &bytes)
}

fn decode_container(kind: u32, bytes: &[u8]) -> Option<String> {
    (kind == DEVPROP_TYPE_GUID && bytes.iter().any(|b| *b != 0)).then_some(())?;
    guid_text(bytes)
}

fn instance_id(set: Handle, device: &SpDevInfoData) -> Option<String> {
    let mut required = 0u32;
    unsafe {
        let _ = SetupDiGetDeviceInstanceIdW(set, device, core::ptr::null_mut(), 0, &mut required);
    }
    if crate::win32::last_error() != ERROR_INSUFFICIENT_BUFFER || required == 0 {
        return None;
    }
    let mut value = vec![0u16; required as usize];
    let ok = unsafe {
        SetupDiGetDeviceInstanceIdW(set, device, value.as_mut_ptr(), required, &mut required)
    };
    if ok == 0 {
        return None;
    }
    while value.last() == Some(&0) {
        value.pop();
    }
    Some(String::from_utf16_lossy(&value))
}

pub(crate) fn bluetooth_container(address: &str) -> Option<String> {
    let set = unsafe {
        crate::win32::SetupDiGetClassDevsW(
            core::ptr::null(),
            core::ptr::null(),
            core::ptr::null_mut(),
            DIGCF_PRESENT | DIGCF_ALLCLASSES,
        )
    };
    if set.is_null() || set == INVALID_HANDLE_VALUE {
        return None;
    }
    let set = DeviceSet(set);
    let mut containers = BTreeSet::new();
    for index in 0..u32::MAX {
        let mut device: SpDevInfoData = unsafe { core::mem::zeroed() };
        device.cb_size = core::mem::size_of::<SpDevInfoData>() as u32;
        if unsafe { SetupDiEnumDeviceInfo(set.0, index, &mut device) } == 0 {
            break;
        }
        let Some(id) = instance_id(set.0, &device) else {
            continue;
        };
        let id = id.to_ascii_uppercase();
        if !is_bluetooth_instance_id(&id) {
            continue;
        }
        let Some(candidate) = property_address(set.0, &device).or_else(|| address_from_id(&id))
        else {
            continue;
        };
        if candidate != address {
            continue;
        }
        if let Some(container) = container_property(set.0, &device) {
            containers.insert(container);
        }
    }
    (containers.len() == 1).then(|| containers.into_iter().next().unwrap())
}

fn hid_interface_container(path: &str) -> Option<String> {
    let set = unsafe {
        crate::win32::SetupDiGetClassDevsW(
            &HID_DEVICE_INTERFACE,
            core::ptr::null(),
            core::ptr::null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
    };
    if set.is_null() || set == INVALID_HANDLE_VALUE {
        return None;
    }
    let set = DeviceSet(set);
    for index in 0..u32::MAX {
        let mut interface = crate::win32::SpDeviceInterfaceData {
            cb_size: core::mem::size_of::<crate::win32::SpDeviceInterfaceData>() as u32,
            ..Default::default()
        };
        if unsafe {
            crate::win32::SetupDiEnumDeviceInterfaces(
                set.0,
                core::ptr::null_mut(),
                &HID_DEVICE_INTERFACE,
                index,
                &mut interface,
            )
        } == 0
        {
            break;
        }
        let mut required = 0u32;
        unsafe {
            let _ = crate::win32::SetupDiGetDeviceInterfaceDetailW(
                set.0,
                &mut interface,
                core::ptr::null_mut(),
                0,
                &mut required,
                core::ptr::null_mut(),
            );
        }
        if crate::win32::last_error() != ERROR_INSUFFICIENT_BUFFER || required == 0 {
            continue;
        }
        let cb_size = if core::mem::size_of::<usize>() == 8 {
            8
        } else {
            6
        };
        let mut buffer = vec![0u8; required as usize];
        unsafe {
            core::ptr::write_unaligned(buffer.as_mut_ptr() as *mut u32, cb_size);
        }
        let mut info: SpDevInfoData = unsafe { core::mem::zeroed() };
        info.cb_size = core::mem::size_of::<SpDevInfoData>() as u32;
        if unsafe {
            crate::win32::SetupDiGetDeviceInterfaceDetailW(
                set.0,
                &mut interface,
                buffer.as_mut_ptr() as *mut c_void,
                required,
                core::ptr::null_mut(),
                &mut info as *mut SpDevInfoData as *mut c_void,
            )
        } == 0
        {
            continue;
        }
        let wide: Vec<u16> = buffer[4..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_ne_bytes([pair[0], pair[1]]))
            .collect();
        let end = wide
            .iter()
            .position(|value| *value == 0)
            .unwrap_or(wide.len());
        let candidate = String::from_utf16_lossy(&wide[..end]);
        if candidate.eq_ignore_ascii_case(path) {
            return container_property(set.0, &info);
        }
    }
    None
}

fn property_address(set: Handle, device: &SpDevInfoData) -> Option<String> {
    let (kind, bytes) = property(set, device, &ADDRESS)?;
    if kind != DEVPROP_TYPE_STRING || bytes.len() < 2 || bytes.len() % 2 != 0 {
        return None;
    }
    let mut value: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_ne_bytes([pair[0], pair[1]]))
        .collect();
    while value.last() == Some(&0) {
        value.pop();
    }
    normalize_address(&String::from_utf16_lossy(&value))
}

fn decode_battery(kind: u32, bytes: &[u8]) -> Option<u8> {
    let level = match (kind, bytes) {
        (kind, [value]) if kind == DEVPROP_TYPE_BYTE => *value,
        (kind, bytes) if kind == DEVPROP_TYPE_UINT32 && bytes.len() == 4 => {
            let value = u32::from_ne_bytes(bytes.try_into().ok()?);
            u8::try_from(value).ok()?
        }
        _ => return None,
    };
    (level <= 100).then_some(level)
}

fn battery_property_with(
    mut get: impl FnMut(&DevPropKey) -> Option<(u32, Vec<u8>)>,
) -> Option<(u32, Vec<u8>)> {
    // Only fall back when the primary property is absent. An invalid primary
    // value must not be hidden by a possibly stale secondary value.
    get(&BATTERY).or_else(|| get(&BATTERY_LIFE))
}

#[derive(Clone, Copy)]
struct TrackedBattery {
    level: u8,
    measured_at: Instant,
}

fn update_battery_times(
    tracked: &mut HashMap<String, TrackedBattery>,
    connected: &BTreeSet<String>,
    batteries: &HashMap<String, u8>,
    now: Instant,
) -> HashMap<String, Instant> {
    tracked.retain(|address, _| connected.contains(address));
    let mut times = HashMap::new();
    for (address, level) in batteries {
        let entry = tracked.entry(address.clone()).or_insert(TrackedBattery {
            level: *level,
            measured_at: now,
        });
        if entry.level != *level {
            entry.level = *level;
            entry.measured_at = now;
        }
        times.insert(address.clone(), entry.measured_at);
    }
    times
}

fn cached_battery_times(
    connected: &BTreeSet<String>,
    batteries: &HashMap<String, u8>,
    now: Instant,
) -> HashMap<String, Instant> {
    static TRACKED: OnceLock<Mutex<HashMap<String, TrackedBattery>>> = OnceLock::new();
    let mut tracked = TRACKED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    update_battery_times(&mut tracked, connected, batteries, now)
}

fn unambiguous_batteries(levels: HashMap<String, BTreeSet<u8>>) -> HashMap<String, u8> {
    levels
        .into_iter()
        .filter_map(|(address, levels)| {
            (levels.len() == 1).then(|| (address, *levels.first().unwrap()))
        })
        .collect()
}

fn bluetooth_address(target: &Target) -> Option<String> {
    if target.backend != BackendId::Bluetooth {
        return None;
    }
    let interface = target.hid().ok()?;
    normalize_address(&interface.serial).or_else(|| {
        interface
            .path
            .strip_prefix("bluetooth:")
            .and_then(normalize_address)
    })
}

fn compact_hex(value: &str) -> String {
    value
        .chars()
        .filter(char::is_ascii_hexdigit)
        .map(|character| character.to_ascii_uppercase())
        .collect()
}

fn standard_hid_matches_address(interface: &HidInterface, address: &str) -> bool {
    normalize_address(&interface.serial).as_deref() == Some(address)
        || compact_hex(&interface.path).contains(address)
}

/// Windows can expose one Bluetooth peripheral through several HID and system
/// battery routes. Prefer the PnP container ID; retain the address/name check
/// as a conservative fallback for older drivers that do not expose it.
pub(crate) fn same_physical_device(first: &Target, second: &Target) -> bool {
    let (bluetooth, standard) = match (first.backend, second.backend) {
        (BackendId::Bluetooth, BackendId::StandardHid) => (first, second),
        (BackendId::StandardHid, BackendId::Bluetooth) => (second, first),
        _ => return false,
    };
    let same_name = bluetooth
        .name
        .trim()
        .eq_ignore_ascii_case(standard.name.trim());
    let Some(address) = bluetooth_address(bluetooth) else {
        return false;
    };
    if let (Some(bluetooth_container), Ok(interface)) =
        (bluetooth_container(&address), standard.hid())
    {
        if hid_interface_container(&interface.path)
            .is_some_and(|container| container == bluetooth_container)
        {
            return true;
        }
    }
    if !same_name || standard.backend != BackendId::StandardHid {
        return false;
    }
    standard
        .hid()
        .is_ok_and(|interface| standard_hid_matches_address(interface, &address))
}

fn property_connected(set: Handle, device: &SpDevInfoData) -> Option<bool> {
    let (kind, bytes) = property(set, device, &AEP_IS_CONNECTED)?;
    if kind != DEVPROP_TYPE_BOOLEAN || bytes.len() != 1 {
        return None;
    }
    Some(bytes[0] != 0)
}

fn property_class_of_device(set: Handle, device: &SpDevInfoData) -> Option<u32> {
    let (kind, bytes) = property(set, device, &CLASS_OF_DEVICE)?;
    if kind != DEVPROP_TYPE_UINT32 || bytes.len() != 4 {
        return None;
    }
    let value = u32::from_ne_bytes(bytes.try_into().ok()?);
    (value != 0).then_some(value)
}

fn registry_string(set: Handle, device: &SpDevInfoData, prop: u32) -> Option<String> {
    let mut required = 0u32;
    unsafe {
        let _ = SetupDiGetDeviceRegistryPropertyW(
            set,
            device,
            prop,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            0,
            &mut required,
        );
    }
    if crate::win32::last_error() != ERROR_INSUFFICIENT_BUFFER
        || required < 2
        || !required.is_multiple_of(2)
    {
        return None;
    }
    let mut bytes = vec![0u8; required as usize];
    let ok = unsafe {
        SetupDiGetDeviceRegistryPropertyW(
            set,
            device,
            prop,
            core::ptr::null_mut(),
            bytes.as_mut_ptr(),
            required,
            &mut required,
        )
    };
    if ok == 0 {
        return None;
    }
    bytes.truncate(required as usize);
    let mut wide: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_ne_bytes([pair[0], pair[1]]))
        .collect();
    while wide.last() == Some(&0) {
        wide.pop();
    }
    let text = String::from_utf16_lossy(&wide).trim().to_string();
    (!text.is_empty()).then_some(text)
}

fn devnode_name(set: Handle, device: &SpDevInfoData) -> Option<String> {
    registry_string(set, device, SPDRP_FRIENDLYNAME)
        .or_else(|| registry_string(set, device, SPDRP_DEVICEDESC))
}

#[derive(Default)]
struct PnpGroup {
    containers: BTreeSet<String>,
    mdr_services: BTreeSet<u128>,
    soundcore_services: BTreeSet<u128>,
    sony_vendor: bool,
    apple_vendor: bool,
    apple_pid: Option<u16>,
    aap_service: bool,
    batteries: BTreeSet<u8>,
    connected_batteries: BTreeSet<u8>,
    inactive_service_batteries: BTreeSet<u8>,
    nodes: usize,
    inherited_nodes: usize,
    ancestor_linked_nodes: usize,
    disconnected_battery_nodes: usize,
    invalid_battery_nodes: usize,
    pnp_connected: Option<bool>,
    class_of_device: u32,
    is_ble: bool,
    is_ble_root: bool,
    is_classic_root: bool,
    has_audio_service: bool,
    is_handsfree: bool,
    root_name: Option<String>,
    battery_name: Option<String>,
}

impl PnpGroup {
    fn selected_batteries(&self) -> &BTreeSet<u8> {
        if self.connected_batteries.is_empty() {
            &self.batteries
        } else {
            &self.connected_batteries
        }
    }

    // A hands-free service can be inactive while the physical headset is still
    // connected through A2DP. Use its Windows battery only after the device's
    // connection has been independently confirmed, and prefer active sources.
    fn batteries_when_connected(&self) -> &BTreeSet<u8> {
        let selected = self.selected_batteries();
        if selected.is_empty() {
            &self.inactive_service_batteries
        } else {
            selected
        }
    }

    fn mdr_request(&self, address: &str, name: &str, class: u32) -> Option<sony_mdr::Request> {
        let major = ((class >> 8) & 0x1f) as u8;
        if major != 0 && major != 4 {
            return None;
        }
        let audio = major == 4 || self.has_audio_service;
        if self.mdr_services.is_empty() && !(self.sony_vendor && audio) {
            return None;
        }
        let services = sony_mdr::SERVICES
            .iter()
            .rev()
            .copied()
            .filter(|s| self.mdr_services.is_empty() || self.mdr_services.contains(s))
            .collect();
        Some(sony_mdr::Request {
            address: parse_address_u64(address)?,
            services,
            earbuds: sony_mdr::earbuds(name),
        })
    }

    fn soundcore_request(
        &self,
        address: &str,
        name: &str,
        class: u32,
    ) -> Option<soundcore::Request> {
        let major = ((class >> 8) & 0x1f) as u8;
        if !soundcore::matches(name) || major != 0 && major != 4 {
            return None;
        }
        let services = self
            .soundcore_services
            .iter()
            .copied()
            .take(2)
            .chain([soundcore::SPP])
            .collect();
        Some(soundcore::Request {
            address: parse_address_u64(address)?,
            services,
        })
    }

    fn airpods_request(&self, address: &str, name: &str, class: u32) -> Option<airpods::Request> {
        let major = ((class >> 8) & 0x1f) as u8;
        if major != 0 && major != 4 {
            return None;
        }
        let apple_audio_pid = self
            .apple_vendor
            .then_some(self.apple_pid)
            .flatten()
            .filter(|pid| pid & 0xff00 == 0x2000);
        // 有明确非 0x20xx 的 Apple PID（如妙控板 0265）且无 AAP 服务时绝不进入 AirPods 路径。
        if self.apple_vendor
            && self.apple_pid.is_some()
            && apple_audio_pid.is_none()
            && !self.aap_service
        {
            return None;
        }
        if apple_audio_pid.is_none() && !self.aap_service && !airpods::matches_name(name) {
            return None;
        }
        Some(airpods::Request {
            address: parse_address_u64(address)?,
            pid: apple_audio_pid,
        })
    }
}

fn parse_apple_pid(instance_id: &str) -> Option<u16> {
    let upper = instance_id.to_ascii_uppercase();
    let v = upper.find("_VID&0001004C")?;
    let rest = &upper[v..];
    let p = rest.find("_PID&")?;
    let hex: String = rest[p + 5..]
        .chars()
        .take_while(char::is_ascii_hexdigit)
        .collect();
    u16::from_str_radix(&hex, 16).ok()
}

struct PnpNode {
    id: String,
    address: Option<String>,
    ancestor_address: Option<String>,
    container: Option<String>,
    connected: Option<bool>,
    class_of_device: u32,
    name: Option<String>,
    battery: Option<u8>,
    has_battery_property: bool,
}

#[derive(Default)]
struct PnpScan {
    groups: HashMap<String, PnpGroup>,
    unresolved_battery_nodes: usize,
}

/// Battery-bearing driver/audio/service nodes may not carry an address.
/// Prefer their actual Bluetooth ancestry, then a unique nonzero Windows
/// container. Names never associate one device with another device's battery.
fn group_pnp_nodes(nodes: Vec<PnpNode>) -> PnpScan {
    let mut containers: HashMap<&str, BTreeSet<&str>> = HashMap::new();
    for node in &nodes {
        if let (Some(container), Some(address)) = (
            &node.container,
            node.address.as_ref().or(node.ancestor_address.as_ref()),
        ) {
            containers.entry(container).or_default().insert(address);
        }
    }
    let mut scan = PnpScan::default();
    for node in &nodes {
        let address = node
            .address
            .as_deref()
            .or(node.ancestor_address.as_deref())
            .or_else(|| {
                let addresses = containers.get(node.container.as_deref()?)?;
                (addresses.len() == 1).then(|| *addresses.first().unwrap())
            });
        let Some(address) = address else {
            scan.unresolved_battery_nodes += usize::from(node.has_battery_property);
            continue;
        };
        let group = scan.groups.entry(address.to_string()).or_default();
        if let Some(id) = &node.container {
            group.containers.insert(id.clone());
        }
        if let Some(service) = node
            .id
            .strip_prefix("BTHENUM\\{")
            .and_then(|s| s.split_once('}'))
            .map(|(s, _)| s)
            .filter(|s| s.len() == 36)
            .and_then(|s| u128::from_str_radix(&s.replace('-', ""), 16).ok())
        {
            if sony_mdr::SERVICES.contains(&service) {
                group.mdr_services.insert(service);
            }
            if soundcore::vendor_service(service) {
                group.soundcore_services.insert(service);
            }
            if service == airpods::AAP_SERVICE {
                group.aap_service = true;
                group.has_audio_service = true;
            }
            group.sony_vendor |= node.id.contains("_VID&0002054C_");
        }
        if node.id.to_ascii_uppercase().contains("_VID&0001004C") {
            group.apple_vendor = true;
            if let Some(pid) = parse_apple_pid(&node.id) {
                if pid & 0xff00 == 0x2000 || group.apple_pid.is_none() {
                    group.apple_pid = Some(pid);
                }
            }
        }
        group.nodes += 1;
        group.inherited_nodes +=
            usize::from(node.address.is_none() && node.ancestor_address.is_none());
        group.ancestor_linked_nodes +=
            usize::from(node.address.is_none() && node.ancestor_address.is_some());
        let is_ble_root = node.id.starts_with("BTHLE\\DEV_");
        let is_classic_root = node.id.starts_with("BTHENUM\\DEV_");
        group.is_ble |= node.id.starts_with("BTHLE");
        group.is_ble_root |= is_ble_root;
        group.is_classic_root |= is_classic_root;
        group.has_audio_service |= ["0000110B-", "0000111E-", "00001108-", "00001131-"]
            .iter()
            .any(|uuid| node.id.contains(uuid));
        if let Some(connected) = node.connected {
            if connected || group.pnp_connected.is_none() {
                group.pnp_connected = Some(connected);
            }
        }
        if group.class_of_device == 0 {
            group.class_of_device = node.class_of_device;
        }
        if (is_ble_root || is_classic_root) && group.root_name.is_none() {
            group.root_name = node
                .name
                .as_deref()
                .map(clean_device_name)
                .filter(|name| !name.is_empty());
        }
        group.invalid_battery_nodes +=
            usize::from(node.has_battery_property && node.battery.is_none());
        if let Some(level) = node.battery {
            if let Some(raw) = &node.name {
                let lower = raw.to_ascii_lowercase();
                group.is_handsfree |= lower.contains("hands-free")
                    || lower.contains("handsfree")
                    || raw.contains("免提");
                if group.battery_name.is_none() {
                    group.battery_name =
                        Some(clean_device_name(raw)).filter(|name| !name.is_empty());
                }
            }
            if node.connected == Some(false) {
                group.disconnected_battery_nodes += 1;
                group.inactive_service_batteries.insert(level);
                continue;
            }
            group.batteries.insert(level);
            if node.connected == Some(true) {
                group.connected_batteries.insert(level);
            }
        }
    }
    scan
}

fn scan_pnp_groups() -> Result<PnpScan, String> {
    let set = unsafe {
        crate::win32::SetupDiGetClassDevsW(
            core::ptr::null(),
            core::ptr::null(),
            core::ptr::null_mut(),
            DIGCF_PRESENT | DIGCF_ALLCLASSES,
        )
    };
    if set.is_null() || set == INVALID_HANDLE_VALUE {
        return Err(format!(
            "SetupDiGetClassDevsW failed: {}",
            crate::win32::last_error()
        ));
    }
    let set = DeviceSet(set);
    let mut nodes = Vec::new();
    for index in 0..u32::MAX {
        let mut device: SpDevInfoData = unsafe { core::mem::zeroed() };
        device.cb_size = core::mem::size_of::<SpDevInfoData>() as u32;
        if unsafe { SetupDiEnumDeviceInfo(set.0, index, &mut device) } == 0 {
            let error = crate::win32::last_error();
            if error != ERROR_NO_MORE_ITEMS {
                return Err(format!("SetupDiEnumDeviceInfo failed: {error}"));
            }
            break;
        }
        let Some(id) = instance_id(set.0, &device) else {
            continue;
        };
        let id = id.to_ascii_uppercase();
        let bluetooth = is_bluetooth_instance_id(&id);
        let battery_property = battery_property_with(|key| property(set.0, &device, key));
        if !bluetooth && battery_property.is_none() {
            continue;
        }
        let address = bluetooth
            .then(|| property_address(set.0, &device).or_else(|| address_from_id(&id)))
            .flatten();
        let ancestor_address = (address.is_none() && battery_property.is_some())
            .then(|| ancestor_bluetooth_address(device.dev_inst))
            .flatten();
        nodes.push(PnpNode {
            id,
            address,
            ancestor_address,
            container: container_property(set.0, &device),
            connected: property_connected(set.0, &device),
            class_of_device: if bluetooth {
                property_class_of_device(set.0, &device).unwrap_or(0)
            } else {
                0
            },
            name: devnode_name(set.0, &device),
            battery: battery_property
                .as_ref()
                .and_then(|(kind, bytes)| decode_battery(*kind, bytes)),
            has_battery_property: battery_property.is_some(),
        });
    }
    Ok(group_pnp_nodes(nodes))
}

fn family_of_with_audio(
    name: &str,
    class_of_device: u32,
    audio_hint: bool,
) -> crate::device::DeviceFamily {
    use crate::device::DeviceFamily;
    let major = ((class_of_device >> 8) & 0x1f) as u8;
    let minor = ((class_of_device >> 2) & 0x3f) as u8;
    match major {
        4 => DeviceFamily::Headset,
        5 if minor & 0x10 != 0 => DeviceFamily::Keyboard,
        5 if minor & 0x20 != 0 => DeviceFamily::Mouse,
        5 if minor == 0x01 || minor == 0x02 => DeviceFamily::Gamepad,
        _ => {
            let lower = name.to_ascii_lowercase();
            if [
                "airpods",
                "earbud",
                "buds",
                "tws",
                "freebuds",
                "enco",
                "wf-1000",
                "wh-1000",
                "ikf",
                "speaker",
                "soundlink",
                "音箱",
                "音响",
            ]
            .iter()
            .any(|kw| lower.contains(kw))
            {
                return DeviceFamily::Headset;
            }
            if [
                "keychron", "mx keys", "k380", "k780", "nuphy", "kzzi", "hhkb",
            ]
            .iter()
            .any(|kw| lower.contains(kw))
            {
                return DeviceFamily::Keyboard;
            }
            if ["mx master", "mx anywhere", "mx vertical", "orochi"]
                .iter()
                .any(|kw| lower.contains(kw))
            {
                return DeviceFamily::Mouse;
            }
            let guessed = crate::device::family_of(name);
            if audio_hint && guessed == DeviceFamily::Unknown {
                DeviceFamily::Headset
            } else {
                guessed
            }
        }
    }
}

fn target(candidate: &Candidate) -> Target {
    let interface = HidInterface {
        path: format!("bluetooth:{}", candidate.address),
        serial: candidate.address.clone(),
        product: candidate.name.clone(),
        vendor_id: 0,
        product_id: 0,
        usage_page: 0,
        usage: 0,
        input_len: 0,
        output_len: 0,
        feature_len: 0,
    };
    let mut target = Target::new(BackendId::Bluetooth, &interface, 0);
    target.family = family_of_with_audio(
        &candidate.name,
        candidate.class_of_device,
        candidate.audio_hint,
    );
    target.verified_identity = true;
    target.battery_source = BatterySource::Windows;
    target
}

fn query_ble_live_status(address: &str, group: &PnpGroup) -> Option<bool> {
    let mac = parse_address_u64(address)?;
    if group.is_ble_root || (group.is_ble && !group.is_classic_root) {
        let mut conn = winrt_connection_status(mac, true);
        if conn.is_none() && group.is_classic_root {
            conn = winrt_connection_status(mac, false);
        }
        if conn == Some(false)
            && group.is_classic_root
            && winrt_connection_status(mac, false) == Some(true)
        {
            conn = Some(true);
        }
        conn
    } else {
        let mut conn = winrt_connection_status(mac, false);
        if conn.is_none() && group.is_ble {
            conn = winrt_connection_status(mac, true);
        }
        conn
    }
}

pub fn poll() -> Result<Poll, String> {
    poll_with_all_protocols(
        connected_devices(),
        scan_pnp_groups(),
        query_ble_live_status,
        sony_mdr::poll,
        soundcore::poll,
        airpods::poll,
    )
}

fn poll_with_all_protocols(
    classic_result: Result<Vec<Candidate>, String>,
    pnp_result: Result<PnpScan, String>,
    mut live_status: impl FnMut(&str, &PnpGroup) -> Option<bool>,
    mut mdr_poll: impl FnMut(&[sony_mdr::Request]) -> HashMap<u64, sony_mdr::Outcome>,
    mut soundcore_poll: impl FnMut(&[soundcore::Request]) -> HashMap<u64, soundcore::Outcome>,
    mut airpods_poll: impl FnMut(&[airpods::Request]) -> HashMap<u64, airpods::Outcome>,
) -> Result<Poll, String> {
    let (mut connected, scan) = match (classic_result, pnp_result) {
        (Ok(classic), Ok(pnp)) => (classic, pnp),
        (Err(_), Ok(pnp)) => (Vec::new(), pnp),
        (_, Err(error)) => {
            mdr_poll(&[]);
            soundcore_poll(&[]);
            airpods_poll(&[]);
            return Err(error);
        }
    };
    let pnp_groups = &scan.groups;

    // 补充经典蓝牙设备缺失的 CoD 与音频服务标记。
    for device in &mut connected {
        if let Some(group) = pnp_groups.get(&device.address) {
            if device.class_of_device == 0 && group.class_of_device != 0 {
                device.class_of_device = group.class_of_device;
            }
            if group.is_handsfree || group.has_audio_service {
                device.audio_hint = true;
            }
        }
    }

    // 合并纯 BLE / GATT 在线设备（仅保留通过 WinRT 或 DEVPKEY_Aep_IsConnected 证实在线的节点）。
    let mut known: BTreeSet<String> = connected.iter().map(|d| d.address.clone()).collect();
    for (address, group) in pnp_groups {
        let name = group
            .root_name
            .clone()
            .or_else(|| group.battery_name.clone())
            .unwrap_or_else(|| "Bluetooth Device".into());
        if known.contains(address) {
            continue;
        }
        // Connection checks must not depend on already having a battery: that
        // circular gate hid headsets and their audio controls after an HFP node
        // became inactive. Never infer a live device from a cached level alone.
        let winrt_conn = live_status(address, group);
        if !is_live_ble_connected(winrt_conn, None, group.pnp_connected) {
            continue;
        }
        known.insert(address.clone());
        connected.push(Candidate {
            address: address.clone(),
            name,
            class_of_device: group.class_of_device,
            audio_hint: group.is_handsfree || group.has_audio_service,
        });
    }
    connected.sort_by(|a, b| a.address.cmp(&b.address));
    for device in &mut connected {
        if soundcore::matches(&device.name) || airpods::matches_name(&device.name) {
            device.audio_hint = true;
        }
    }

    let batteries = unambiguous_batteries(
        connected
            .iter()
            .filter_map(|device| {
                let group = pnp_groups.get(&device.address)?;
                Some((
                    device.address.clone(),
                    group.batteries_when_connected().clone(),
                ))
            })
            .collect(),
    );

    let requests: Vec<_> = connected
        .iter()
        .filter_map(|device| {
            pnp_groups.get(&device.address)?.mdr_request(
                &device.address,
                &device.name,
                device.class_of_device,
            )
        })
        .collect();
    let mut mdr = mdr_poll(&requests);
    let soundcore_requests: Vec<_> = connected
        .iter()
        .filter_map(|device| {
            pnp_groups
                .get(&device.address)
                .unwrap_or(&PnpGroup::default())
                .soundcore_request(&device.address, &device.name, device.class_of_device)
        })
        .collect();
    let mut soundcore = soundcore_poll(&soundcore_requests);
    let airpods_requests: Vec<_> = connected
        .iter()
        .filter_map(|device| {
            pnp_groups
                .get(&device.address)
                .unwrap_or(&PnpGroup::default())
                .airpods_request(&device.address, &device.name, device.class_of_device)
        })
        .collect();
    let mut airpods = airpods_poll(&airpods_requests);
    // Upstream normally consumes asynchronous samples on the next tray tick.
    // Reuse this address set without scanning PnP again. No requests means no wait.
    let until = Instant::now() + Duration::from_millis(720);
    while Instant::now() < until
        && (requests
            .iter()
            .any(|r| !mdr.get(&r.address).is_some_and(|o| o.sample.is_some()))
            || soundcore_requests.iter().any(|r| {
                !soundcore
                    .get(&r.address)
                    .is_some_and(|o| o.sample.is_some())
            })
            || airpods_requests
                .iter()
                .any(|r| !airpods.get(&r.address).is_some_and(|o| o.sample.is_some())))
    {
        std::thread::sleep(Duration::from_millis(45));
        if !requests.is_empty() {
            mdr = mdr_poll(&requests);
        }
        if !soundcore_requests.is_empty() {
            soundcore = soundcore_poll(&soundcore_requests);
        }
        if !airpods_requests.is_empty() {
            airpods = airpods_poll(&airpods_requests);
        }
    }
    if !airpods_requests.is_empty() {
        airpods_poll(&[]);
    }

    let now = Instant::now();
    let connected_addresses: BTreeSet<String> = connected
        .iter()
        .map(|device| device.address.clone())
        .collect();
    let battery_times = cached_battery_times(&connected_addresses, &batteries, now);
    let mut present = BTreeSet::new();
    let mut snapshots = Vec::new();
    for device in connected {
        let mut target = target(&device);
        if let Some(group) = pnp_groups
            .get(&device.address)
            .filter(|g| g.containers.len() == 1)
        {
            if let Endpoint::Hid(interface) = &mut target.endpoint {
                interface.serial = group.containers.first().cloned().unwrap_or_default();
            }
        } else if let Endpoint::Hid(interface) = &mut target.endpoint {
            interface.serial.clear();
        }
        present.insert(target.channel_key());
        let fresh_mdr = parse_address_u64(&device.address)
            .and_then(|address| mdr.get(&address))
            .and_then(|outcome| outcome.sample.as_ref())
            .filter(|sample| {
                now.saturating_duration_since(sample.measured_at) < sony_mdr::SAMPLE_LIFETIME
            });
        let fresh_soundcore = parse_address_u64(&device.address)
            .and_then(|address| soundcore.get(&address))
            .and_then(|outcome| outcome.sample.as_ref())
            .filter(|sample| {
                now.saturating_duration_since(sample.measured_at) < soundcore::SAMPLE_LIFETIME
            });
        let fresh_airpods = parse_address_u64(&device.address)
            .and_then(|address| airpods.get(&address))
            .and_then(|outcome| outcome.sample.as_ref())
            .filter(|sample| {
                now.saturating_duration_since(sample.measured_at) < airpods::SAMPLE_LIFETIME
            })
            .and_then(|sample| {
                sample
                    .battery()
                    .map(|battery| (battery, sample.measured_at))
            });
        let (battery, battery_at) = if let Some(sample) = fresh_soundcore {
            target.battery_source = BatterySource::Soundcore;
            (Some(sample.battery()), Some(sample.measured_at))
        } else if let Some(sample) = fresh_mdr {
            target.battery_source = BatterySource::SonyMdr;
            (Some(sample.battery()), Some(sample.measured_at))
        } else if let Some((battery, measured_at)) = fresh_airpods {
            target.battery_source = BatterySource::AirPods;
            (Some(battery), Some(measured_at))
        } else if let Some(level) = batteries.get(&device.address).copied() {
            (
                Some(Battery {
                    percent: Some(level),
                    estimated_percent: None,
                    charging: None,
                    voltage_mv: None,
                    approximate: false,
                    level: None,
                }),
                battery_times.get(&device.address).copied(),
            )
        } else if target.family == DeviceFamily::Headset {
            (None, None)
        } else {
            continue;
        };
        let battery_unavailable = battery.is_none();
        snapshots.push(Snapshot {
            target,
            battery,
            dpi: Dpi::default(),
            polling_rate: Default::default(),
            sensor_mode: Default::default(),
            connected: true,
            battery_at,
            battery_unavailable,
        });
    }
    Ok(Poll {
        snapshots,
        present_channels: Some(present),
        ..Default::default()
    })
}
