#![allow(non_snake_case, non_camel_case_types)]

use core::ffi::c_void;

pub type Handle = *mut c_void;
pub const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;

// ---- 访问权限 / 打开方式 ----
pub const GENERIC_READ: u32 = 0x8000_0000;
pub const GENERIC_WRITE: u32 = 0x4000_0000;
/// 必须同时给 READ 和 WRITE：Armoury Crate / GearLink 可能同时开着这个句柄。
pub const FILE_SHARE_READ: u32 = 0x0000_0001;
pub const FILE_SHARE_WRITE: u32 = 0x0000_0002;
pub const OPEN_EXISTING: u32 = 3;
pub const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;

// ---- SetupDi 标志 ----
pub const DIGCF_PRESENT: u32 = 0x0000_0002;
pub const DIGCF_DEVICEINTERFACE: u32 = 0x0000_0010;

// ---- 错误码 ----
pub const ERROR_NO_MORE_ITEMS: u32 = 259;
pub const ERROR_IO_PENDING: u32 = 997;

pub const WAIT_OBJECT_0: u32 = 0;
/// 上一个持有者崩溃了，内核把互斥体交给我们。**要当成拿到锁继续干活**，
/// 不是失败 —— 不处理会导致崩溃后整个功能永久卡死。
pub const WAIT_ABANDONED: u32 = 0x80;
/// 超时。等不到就放弃本次操作，不要阻塞。
pub const WAIT_TIMEOUT: u32 = 0x102;

/// HID 的设备接口 GUID：{4d1e55b2-f16f-11cf-88cb-001111000030}
/// 运行时由 `HidD_GetHidGuid` 取，避免手抄出错。
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

#[repr(C)]
pub struct SpDeviceInterfaceData {
    pub cb_size: u32,
    pub interface_class_guid: Guid,
    pub flags: u32,
    pub reserved: usize,
}

impl Default for SpDeviceInterfaceData {
    fn default() -> Self {
        Self {
            cb_size: core::mem::size_of::<Self>() as u32,
            interface_class_guid: Guid::default(),
            flags: 0,
            reserved: 0,
        }
    }
}

#[repr(C)]
#[derive(Default)]
pub struct HiddAttributes {
    pub size: u32,
    pub vendor_id: u16,
    pub product_id: u16,
    pub version_number: u16,
}

#[repr(C)]
#[derive(Default)]
pub struct HidpCaps {
    pub usage: u16,
    pub usage_page: u16,
    pub input_report_byte_length: u16,
    pub output_report_byte_length: u16,
    pub feature_report_byte_length: u16,
    pub reserved: [u16; 17],
    pub number_link_collection_nodes: u16,
    pub number_input_button_caps: u16,
    pub number_input_value_caps: u16,
    pub number_input_data_indices: u16,
    pub number_output_button_caps: u16,
    pub number_output_value_caps: u16,
    pub number_output_data_indices: u16,
    pub number_feature_button_caps: u16,
    pub number_feature_value_caps: u16,
    pub number_feature_data_indices: u16,
}

/// `OVERLAPPED` 在 x64 上 32 字节：2 个 ULONG_PTR + 2 个 DWORD + 1 个 HANDLE。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Overlapped {
    pub internal: usize,
    pub internal_high: usize,
    pub offset: u32,
    pub offset_high: u32,
    pub h_event: Handle,
}

impl Default for Overlapped {
    fn default() -> Self {
        Self {
            internal: 0,
            internal_high: 0,
            offset: 0,
            offset_high: 0,
            h_event: core::ptr::null_mut(),
        }
    }
}

// ============ kernel32 ============
#[link(name = "kernel32")]
extern "system" {
    pub fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        sec: *mut c_void,
        disposition: u32,
        flags: u32,
        template: Handle,
    ) -> Handle;

    pub fn ReadFile(
        h: Handle,
        buf: *mut c_void,
        to_read: u32,
        read: *mut u32,
        ov: *mut Overlapped,
    ) -> i32;

    pub fn WriteFile(
        h: Handle,
        buf: *const c_void,
        to_write: u32,
        written: *mut u32,
        ov: *mut Overlapped,
    ) -> i32;
    pub fn DeviceIoControl(
        h: Handle,
        code: u32,
        input: *mut c_void,
        input_len: u32,
        output: *mut c_void,
        output_len: u32,
        returned: *mut u32,
        ov: *mut Overlapped,
    ) -> i32;

    pub fn CloseHandle(h: Handle) -> i32;
    pub fn CreateEventW(
        sec: *mut c_void,
        manual_reset: i32,
        initial: i32,
        name: *const u16,
    ) -> Handle;

    pub fn WaitForSingleObject(h: Handle, ms: u32) -> u32;

    pub fn GetOverlappedResult(
        h: Handle,
        ov: *mut Overlapped,
        transferred: *mut u32,
        wait: i32,
    ) -> i32;

    pub fn CancelIoEx(h: Handle, ov: *mut Overlapped) -> i32;

    pub fn GetLastError() -> u32;
    pub fn LoadLibraryW(name: *const u16) -> Handle;

    pub fn GetProcAddress(module: Handle, name: *const u8) -> *mut c_void;
    pub fn CreateMutexW(sec: *mut c_void, initial_owner: i32, name: *const u16) -> Handle;

    /// 释放互斥体。返回 0 表示成功。
    pub fn ReleaseMutex(h: Handle) -> i32;
    pub fn GetModuleHandleW(name: *const u16) -> Handle;
    pub fn FreeLibrary(module: Handle) -> i32;
    // 虚拟串口控制（Sony INZONE H9 一代 USB CDC 电量查询）
    pub fn GetCommState(h: Handle, dcb: *mut winapi::um::winbase::DCB) -> i32;
    pub fn SetCommState(h: Handle, dcb: *mut winapi::um::winbase::DCB) -> i32;
    pub fn SetCommTimeouts(h: Handle, timeouts: *mut winapi::um::winbase::COMMTIMEOUTS) -> i32;
    pub fn PurgeComm(h: Handle, flags: u32) -> i32;
}
// ============ setupapi ============
#[repr(C)]
pub struct SpDevInfoData {
    pub cb_size: u32,
    pub class_guid: Guid,
    pub dev_inst: u32,
    pub reserved: usize,
}

impl Default for SpDevInfoData {
    fn default() -> Self {
        Self {
            cb_size: core::mem::size_of::<Self>() as u32,
            class_guid: Guid::default(),
            dev_inst: 0,
            reserved: 0,
        }
    }
}

pub const SPDRP_FRIENDLYNAME: u32 = 0x0000_000C;

#[link(name = "setupapi")]
extern "system" {
    pub fn SetupDiGetClassDevsW(
        class_guid: *const Guid,
        enumerator: *const u16,
        parent: Handle,
        flags: u32,
    ) -> Handle;

    pub fn SetupDiEnumDeviceInfo(
        dev_info: Handle,
        member_index: u32,
        dev_info_data: *mut SpDevInfoData,
    ) -> i32;

    pub fn SetupDiGetDeviceRegistryPropertyW(
        dev_info: Handle,
        dev_info_data: *const SpDevInfoData,
        property: u32,
        property_reg_data_type: *mut u32,
        property_buffer: *mut u8,
        property_buffer_size: u32,
        required_size: *mut u32,
    ) -> i32;

    pub fn SetupDiEnumDeviceInterfaces(
        dev_info: Handle,
        dev_info_data: *mut c_void,
        class_guid: *const Guid,
        index: u32,
        data: *mut SpDeviceInterfaceData,
    ) -> i32;

    pub fn SetupDiGetDeviceInterfaceDetailW(
        dev_info: Handle,
        data: *mut SpDeviceInterfaceData,
        detail: *mut c_void,
        detail_size: u32,
        required: *mut u32,
        dev_info_data: *mut c_void,
    ) -> i32;

    pub fn SetupDiDestroyDeviceInfoList(dev_info: Handle) -> i32;
}

// ============ hid.dll（运行时加载）============
// 注意返回类型：`BOOLEAN` 是 1 字节（BYTE），不是 4 字节的 `BOOL`。
// 用 u8 承接才能保证只读 AL 寄存器，不会被 EAX 高位的垃圾影响。
pub type FnHidDGetHidGuid = unsafe extern "system" fn(*mut Guid);
pub type FnHidDGetAttributes = unsafe extern "system" fn(Handle, *mut HiddAttributes) -> u8;
pub type FnHidDGetPreparsedData = unsafe extern "system" fn(Handle, *mut *mut c_void) -> u8;
pub type FnHidDFreePreparsedData = unsafe extern "system" fn(*mut c_void) -> u8;
pub type FnHidPGetCaps = unsafe extern "system" fn(*mut c_void, *mut HidpCaps) -> i32;
pub type FnHidDGetProductString = unsafe extern "system" fn(Handle, *mut u16, u32) -> u8;
pub type FnHidDGetSerialNumberString = unsafe extern "system" fn(Handle, *mut u16, u32) -> u8;
pub type FnHidDGetFeature = unsafe extern "system" fn(Handle, *mut u8, u32) -> u8;
pub type FnHidPGetValueCaps = unsafe extern "system" fn(
    u32,
    *mut winapi::shared::hidpi::HIDP_VALUE_CAPS,
    *mut u16,
    *mut c_void,
) -> i32;
pub type FnHidPGetButtonCaps = unsafe extern "system" fn(
    u32,
    *mut winapi::shared::hidpi::HIDP_BUTTON_CAPS,
    *mut u16,
    *mut c_void,
) -> i32;
pub type FnHidPGetUsageValue =
    unsafe extern "system" fn(u32, u16, u16, u16, *mut u32, *mut c_void, *mut u8, u32) -> i32;
pub type FnHidPInitializeReportForID =
    unsafe extern "system" fn(u32, u8, *mut c_void, *mut u8, u32) -> i32;

/// hid.dll 的函数表。进程内只加载一次（见 [`HidApi::load`]）。
///
/// `Copy` 是故意的：表里全是函数指针与模块句柄，复制一份是零成本的，
/// 这样调用方拿到的是「缓存表的副本」而不是引用，签名不用改。
///
/// 模块句柄**故意不释放**：多个 `HidDevice` 可能还持有这里的函数指针，
/// `FreeLibrary` 会在退出路径上踩空；进程结束时由系统回收即可。
#[derive(Clone, Copy)]
pub struct HidApi {
    _module: Handle,
    pub get_hid_guid: FnHidDGetHidGuid,
    pub get_attributes: FnHidDGetAttributes,
    pub get_preparsed_data: FnHidDGetPreparsedData,
    pub free_preparsed_data: FnHidDFreePreparsedData,
    pub get_caps: FnHidPGetCaps,
    pub get_product_string: FnHidDGetProductString,
    pub get_serial_number_string: FnHidDGetSerialNumberString,
    pub get_feature: FnHidDGetFeature,
    pub get_value_caps: FnHidPGetValueCaps,
    pub get_button_caps: FnHidPGetButtonCaps,
    pub get_usage_value: FnHidPGetUsageValue,
    pub initialize_report_for_id: FnHidPInitializeReportForID,
}

// 表里只有模块句柄与函数指针，跨线程共享是安全的（hid.dll 的导出函数无状态）。
unsafe impl Send for HidApi {}
unsafe impl Sync for HidApi {}

/// 进程级缓存。用 `Mutex<Option<_>>` 而不是 `OnceLock<Result<_>>`：
/// 加载失败（比如 hid.dll 被临时挡住）不能变成永久失败，要允许下次重试。
static HID_API: std::sync::Mutex<Option<HidApi>> = std::sync::Mutex::new(None);

struct PendingHidModule<Release: FnMut(Handle)> {
    module: Option<Handle>,
    release: Release,
}

impl<Release: FnMut(Handle)> Drop for PendingHidModule<Release> {
    fn drop(&mut self) {
        if let Some(module) = self.module.take() {
            (self.release)(module);
        }
    }
}

impl HidApi {
    /// 取 hid.dll 函数表。首次调用加载并缓存，之后只复制一份。
    pub fn load() -> Result<HidApi, String> {
        let mut g = HID_API.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(api) = *g {
            return Ok(api);
        }
        let api = unsafe { Self::load_uncached() }?; // 失败故意不写缓存
        *g = Some(api);
        Ok(api)
    }

    unsafe fn load_uncached() -> Result<HidApi, String> {
        Self::load_with(
            || {
                let name = to_wide("hid.dll");
                let module = LoadLibraryW(name.as_ptr());
                if module.is_null() || module == INVALID_HANDLE_VALUE {
                    Err(GetLastError())
                } else {
                    Ok(module)
                }
            },
            |module, name| GetProcAddress(module, name.as_ptr()),
            |module| {
                FreeLibrary(module);
            },
        )
    }

    unsafe fn load_with(
        load: impl FnOnce() -> Result<Handle, u32>,
        mut symbol: impl FnMut(Handle, &[u8]) -> *mut c_void,
        release: impl FnMut(Handle),
    ) -> Result<HidApi, String> {
        unsafe {
            let module =
                load().map_err(|error| format!("无法加载 hid.dll（GetLastError={error}）"))?;
            let mut pending = PendingHidModule {
                module: Some(module),
                release,
            };

            macro_rules! take {
                ($name:literal, $ty:ty) => {{
                    let p = symbol(module, concat!($name, "\0").as_bytes());
                    if p.is_null() {
                        return Err(format!("hid.dll 缺少导出函数 {}", $name));
                    }
                    core::mem::transmute::<*mut c_void, $ty>(p)
                }};
            }

            let api = HidApi {
                _module: module,
                get_hid_guid: take!("HidD_GetHidGuid", FnHidDGetHidGuid),
                get_attributes: take!("HidD_GetAttributes", FnHidDGetAttributes),
                get_preparsed_data: take!("HidD_GetPreparsedData", FnHidDGetPreparsedData),
                free_preparsed_data: take!("HidD_FreePreparsedData", FnHidDFreePreparsedData),
                get_caps: take!("HidP_GetCaps", FnHidPGetCaps),
                get_product_string: take!("HidD_GetProductString", FnHidDGetProductString),
                get_serial_number_string: take!(
                    "HidD_GetSerialNumberString",
                    FnHidDGetSerialNumberString
                ),
                get_feature: take!("HidD_GetFeature", FnHidDGetFeature),
                get_value_caps: take!("HidP_GetValueCaps", FnHidPGetValueCaps),
                get_button_caps: take!("HidP_GetButtonCaps", FnHidPGetButtonCaps),
                get_usage_value: take!("HidP_GetUsageValue", FnHidPGetUsageValue),
                initialize_report_for_id: take!(
                    "HidP_InitializeReportForID",
                    FnHidPInitializeReportForID
                ),
            };
            pending.module = None;
            Ok(api)
        }
    }
}

// ============ 小工具 ============
/// Rust 字符串转以 NUL 结尾的 UTF-16（Win32 W 系列 API 用）。
pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(core::iter::once(0)).collect()
}

/// 取 last-error 并清掉（格式化成人类可读的错误码）。
pub fn last_error() -> u32 {
    unsafe { GetLastError() }
}
