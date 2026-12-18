//! HID Usage Tables: Generic Device Controls / Battery Strength (06:20).
//! 只读取描述符公开的电量字段；不把毫伏或剩余容量当百分比。
use super::*;
use crate::device::BatteryPercent;
use crate::win32::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, OnceLock},
    time::Instant,
};
use winapi::shared::hidpi::HIDP_VALUE_CAPS;
use winapi::um::cfgmgr32::{CM_Get_Device_IDW, CM_Get_Parent, CR_SUCCESS, MAX_DEVICE_ID_LEN};

pub struct StandardHid;

struct Descriptor {
    handle: Handle,
    preparsed: *mut core::ffi::c_void,
    api: HidApi,
}

impl Descriptor {
    fn open(api: &HidApi, interface: &HidInterface) -> Result<Self, String> {
        let path = to_wide(&interface.path);
        let handle = unsafe {
            CreateFileW(
                path.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                core::ptr::null_mut(),
                OPEN_EXISTING,
                0,
                core::ptr::null_mut(),
            )
        };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err("HID 描述符不可读取".into());
        }
        let mut preparsed = core::ptr::null_mut();
        if unsafe { (api.get_preparsed_data)(handle, &mut preparsed) } == 0 {
            unsafe {
                CloseHandle(handle);
            }
            return Err("HID 描述符不可解析".into());
        }
        Ok(Self {
            handle,
            preparsed,
            api: *api,
        })
    }

    fn battery_caps(&self, report_type: u32) -> Vec<HIDP_VALUE_CAPS> {
        let mut caps = HidpCaps::default();
        if unsafe { (self.api.get_caps)(self.preparsed, &mut caps) } < 0 {
            return Vec::new();
        }
        let mut length = if report_type == 2 {
            caps.number_feature_value_caps
        } else {
            caps.number_input_value_caps
        };
        if length == 0 || length > 512 {
            return Vec::new();
        }
        let mut values: Vec<HIDP_VALUE_CAPS> = (0..length)
            .map(|_| unsafe { core::mem::zeroed() })
            .collect();
        if unsafe {
            (self.api.get_value_caps)(
                report_type,
                values.as_mut_ptr(),
                &mut length,
                self.preparsed,
            )
        } < 0
        {
            return Vec::new();
        }
        values.truncate(usize::from(length));
        values.retain(|value| {
            let contains = unsafe {
                if value.IsRange != 0 {
                    let range = value.u.Range();
                    range.UsageMin <= 0x20 && range.UsageMax >= 0x20
                } else {
                    value.u.NotRange().Usage == 0x20
                }
            };
            value.UsagePage == 6
                && contains
                && value.ReportCount == 1
                && value.LogicalMin >= 0
                && value.LogicalMax > value.LogicalMin
        });
        values
    }

    fn percent(
        &self,
        report_type: u32,
        cap: &HIDP_VALUE_CAPS,
        report: &mut [u8],
    ) -> Option<BatteryPercent> {
        if report.first().copied() != Some(cap.ReportID) {
            return None;
        }
        let mut value = 0;
        let status = unsafe {
            (self.api.get_usage_value)(
                report_type,
                6,
                cap.LinkCollection,
                0x20,
                &mut value,
                self.preparsed,
                report.as_mut_ptr(),
                report.len() as u32,
            )
        };
        if status < 0 {
            return None;
        }
        normalize_percent(value, cap.LogicalMin, cap.LogicalMax)
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        unsafe {
            (self.api.free_preparsed_data)(self.preparsed);
            CloseHandle(self.handle);
        }
    }
}

fn normalize_percent(value: u32, minimum: i32, maximum: i32) -> Option<BatteryPercent> {
    if minimum < 0 || maximum <= minimum || value < minimum as u32 || value > maximum as u32 {
        return None;
    }
    let span = (maximum - minimum) as u64;
    Some(BatteryPercent {
        value: ((u64::from(value - minimum as u32) * 100 + span / 2) / span) as u8,
        approximate: minimum != 0 || maximum != 100,
    })
}

fn battery(value: BatteryPercent) -> Battery {
    // Keep descriptor-scaled strengths separate from native percentages. In
    // particular a 0..4 descriptor supplies five levels, not exact 25% steps.
    Battery {
        percent: (!value.approximate).then_some(value.value),
        estimated_percent: value.approximate.then_some(value.value),
        charging: None,
        voltage_mv: None,
        approximate: value.approximate,
        level: None,
    }
}

fn reserved_by_rog(interface: &HidInterface) -> bool {
    interface.vendor_id == crate::hid::VID_ASUS
        && (crate::devices::find(interface.product_id).is_some()
            || crate::devices::find_dongle(interface.product_id).is_some())
}

#[link(name = "setupapi")]
extern "system" {
    fn SetupDiCreateDeviceInfoList(class: *const Guid, parent: Handle) -> Handle;
    fn SetupDiOpenDeviceInterfaceW(
        set: Handle,
        path: *const u16,
        flags: u32,
        interface: *mut SpDeviceInterfaceData,
    ) -> i32;
}

fn interface_devnode(path: &str) -> Option<u32> {
    if path.is_empty() || path.contains('\0') {
        return None;
    }
    let set = unsafe { SetupDiCreateDeviceInfoList(core::ptr::null(), core::ptr::null_mut()) };
    if set.is_null() || set == INVALID_HANDLE_VALUE {
        return None;
    }
    let result = (|| {
        let mut interface = SpDeviceInterfaceData::default();
        if unsafe { SetupDiOpenDeviceInterfaceW(set, to_wide(path).as_ptr(), 0, &mut interface) }
            == 0
            || interface.flags & 1 == 0
        {
            return None;
        }
        let mut device = SpDevInfoData::default();
        let status = unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                set,
                &mut interface,
                core::ptr::null_mut(),
                0,
                core::ptr::null_mut(),
                (&mut device as *mut SpDevInfoData).cast(),
            )
        };
        (status == 0 && last_error() == winapi::shared::winerror::ERROR_INSUFFICIENT_BUFFER)
            .then_some(device.dev_inst)
    })();
    unsafe {
        SetupDiDestroyDeviceInfoList(set);
    }
    result
}

fn usb_group_with(
    interface: &HidInterface,
    mut instance: u32,
    mut device_id: impl FnMut(u32) -> Option<String>,
    mut parent: impl FnMut(u32) -> Option<u32>,
) -> Option<String> {
    let expected = format!(
        "vid_{:04x}&pid_{:04x}",
        interface.vendor_id, interface.product_id
    );
    let mut visited = BTreeSet::new();
    for _ in 0..32 {
        if !visited.insert(instance) {
            return None;
        }
        let identity = device_id(instance)?.to_ascii_lowercase();
        let parts: Vec<_> = identity.split('\\').collect();
        if parts.len() != 3 || parts[2].is_empty() || identity.contains('\0') {
            return None;
        }
        match parts[0] {
            "usb" if parts[1] == expected => return Some(identity),
            "usb" => {
                let suffix = parts[1].strip_prefix(&format!("{expected}&mi_"))?;
                if suffix.len() != 2 || !suffix.bytes().all(|value| value.is_ascii_hexdigit()) {
                    return None;
                }
            }
            "hid" => (),
            _ => return None,
        }
        instance = parent(instance)?;
    }
    None
}

fn usb_group(interface: &HidInterface) -> Option<String> {
    if interface.serial.is_empty() {
        return None;
    }
    physical_usb_parent(interface)
}

// The Windows USB instance identifies the attached receiver even when its
// firmware does not publish a serial number. Never infer it from a HID path.
pub(super) fn physical_usb_parent(interface: &HidInterface) -> Option<String> {
    usb_group_with(
        interface,
        interface_devnode(&interface.path)?,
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

fn target_for(interface: &HidInterface, physical_group: Option<&str>) -> Target {
    let mut target = Target::new(BackendId::StandardHid, interface, 0);
    let identity = physical_group
        .filter(|_| !interface.serial.is_empty())
        .map_or_else(
            || format!("path:{}", interface.path.to_ascii_lowercase()),
            |group| {
                format!(
                    "physical:{}:{}:serial:{}:{}",
                    group.len(),
                    group.to_ascii_lowercase(),
                    interface.serial.len(),
                    interface.serial
                )
            },
        );
    target.key = crate::device::stable_key(&format!(
        "Standard HID:{:04x}:{:04x}:{identity}",
        interface.vendor_id, interface.product_id
    ));
    target
}

type Presence = BTreeMap<String, Arc<()>>;
type Sample = (BatteryPercent, Instant);

#[derive(Default)]
struct CachedDevice {
    generation: Arc<()>,
    members: BTreeSet<String>,
    sample: Option<Sample>,
}

#[derive(Default)]
struct Cache {
    presence: Presence,
    devices: BTreeMap<String, CachedDevice>,
}

struct ReadLease {
    key: String,
    path: String,
    presence: Arc<()>,
    generation: Arc<()>,
}

impl Cache {
    fn observe(&mut self, report: &crate::hid::EnumerateReport) -> Presence {
        let paths: BTreeSet<_> = report
            .interfaces
            .iter()
            .map(|interface| interface.path.to_ascii_lowercase())
            .chain(
                report
                    .skipped
                    .iter()
                    .map(|entry| entry.path.to_ascii_lowercase()),
            )
            .collect();
        self.presence.retain(|path, _| paths.contains(path));
        for path in paths {
            self.presence.entry(path).or_default();
        }
        self.devices.retain(|_, device| {
            device
                .members
                .retain(|path| self.presence.contains_key(path));
            !device.members.is_empty()
        });
        self.presence.clone()
    }

    fn register(&mut self, target: &Target, presence: &Arc<()>) -> bool {
        let path = target.channel_key().to_ascii_lowercase();
        if !self
            .presence
            .get(&path)
            .is_some_and(|current| Arc::ptr_eq(current, presence))
        {
            return false;
        }
        self.devices.retain(|key, device| {
            if *key != target.key {
                device.members.remove(&path);
            }
            !device.members.is_empty()
        });
        self.devices
            .entry(target.key.clone())
            .or_default()
            .members
            .insert(path);
        true
    }

    fn lease(&self, target: &Target) -> Result<ReadLease, String> {
        let path = target.channel_key().to_ascii_lowercase();
        let device = self
            .devices
            .get(&target.key)
            .filter(|device| device.members.contains(&path))
            .ok_or("HID 设备身份需要重新枚举")?;
        Ok(ReadLease {
            key: target.key.clone(),
            path: path.clone(),
            presence: self.presence.get(&path).ok_or("HID 接口已移除")?.clone(),
            generation: device.generation.clone(),
        })
    }

    fn sample(
        &mut self,
        lease: &ReadLease,
        percent: Option<BatteryPercent>,
        now: Instant,
    ) -> Result<Option<Sample>, String> {
        if !self
            .presence
            .get(&lease.path)
            .is_some_and(|current| Arc::ptr_eq(current, &lease.presence))
        {
            return Err("HID 接口在读取期间重新枚举".into());
        }
        let device = self
            .devices
            .get_mut(&lease.key)
            .filter(|device| {
                Arc::ptr_eq(&device.generation, &lease.generation)
                    && device.members.contains(&lease.path)
            })
            .ok_or("HID 设备身份在读取期间改变")?;
        if let Some(percent) = percent {
            if device.sample.is_none_or(|(_, taken)| now >= taken) {
                device.sample = Some((percent, now));
            }
        }
        device.sample = device.sample.filter(|(_, taken)| {
            now.saturating_duration_since(*taken) < BackendId::StandardHid.sample_lifetime()
        });
        Ok(device.sample)
    }
}

fn cache() -> &'static Mutex<Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn observe_presence_with(
    cache: &Mutex<Cache>,
    scan: impl FnOnce() -> Result<crate::hid::EnumerateReport, String>,
) -> Result<Presence, String> {
    let mut cache = cache.lock().unwrap_or_else(|error| error.into_inner());
    Ok(cache.observe(&scan()?))
}

fn complete_read(
    cache: &mut Cache,
    lease: &ReadLease,
    target: &Target,
    percent: Option<BatteryPercent>,
    now: Instant,
) -> Result<Snapshot, String> {
    let (percent, measured) = cache
        .sample(lease, percent, now)?
        .ok_or("设备无有效电量回报")?;
    Ok(Snapshot {
        target: target.clone(),
        connected: true,
        battery_unavailable: false,
        battery_at: Some(measured),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
        dpi: Dpi::default(),
        battery: Some(battery(percent)),
    })
}

impl DeviceBackend for StandardHid {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        let presence = observe_presence_with(cache(), || enumeration::scan(api))?;
        let mut targets = Vec::new();
        for interface in interfaces {
            if reserved_by_rog(interface) {
                continue;
            }
            let Ok(descriptor) = Descriptor::open(api, interface) else {
                continue;
            };
            if !descriptor.battery_caps(2).is_empty() || !descriptor.battery_caps(0).is_empty() {
                let target = target_for(interface, usb_group(interface).as_deref());
                let Some(epoch) = presence.get(&interface.path.to_ascii_lowercase()) else {
                    continue;
                };
                if cache()
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .register(&target, epoch)
                {
                    targets.push(target);
                }
            }
        }
        Ok(targets)
    }

    fn read(&self, api: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        let lease = cache()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .lease(target)?;
        let interface = target.hid()?;
        if target_for(interface, usb_group(interface).as_deref()).key != target.key {
            return Err("HID 设备身份需要重新枚举".into());
        }
        let descriptor = Descriptor::open(api, target.hid()?)?;
        let mut percent = None;
        for cap in descriptor.battery_caps(2) {
            let started = std::time::Instant::now();
            if let Some(mut report) =
                crate::hid::query_report(target.hid()?, cap.ReportID, true, 160)
            {
                percent = descriptor.percent(2, &cap, &mut report);
                trace::record(
                    target.hid()?,
                    BackendId::StandardHid,
                    "feature-report",
                    0x0620,
                    cap.ReportID,
                    target.hid()?.feature_len as usize,
                    report.len(),
                    started,
                    if percent.is_some() {
                        trace::Outcome::Ok
                    } else {
                        trace::Outcome::InvalidData
                    },
                );
                if percent.is_some() {
                    break;
                }
            } else {
                trace::record(
                    target.hid()?,
                    BackendId::StandardHid,
                    "feature-report",
                    0x0620,
                    cap.ReportID,
                    target.hid()?.feature_len as usize,
                    0,
                    started,
                    trace::Outcome::NoReply,
                );
            }
        }
        if percent.is_none() {
            let caps = descriptor.battery_caps(0);
            for cap in &caps {
                let started = std::time::Instant::now();
                if let Some(mut report) =
                    crate::hid::query_report(target.hid()?, cap.ReportID, false, 160)
                {
                    percent = descriptor.percent(0, cap, &mut report);
                    trace::record(
                        target.hid()?,
                        BackendId::StandardHid,
                        "input-report",
                        0x0620,
                        cap.ReportID,
                        target.hid()?.input_len as usize,
                        report.len(),
                        started,
                        if percent.is_some() {
                            trace::Outcome::Ok
                        } else {
                            trace::Outcome::InvalidData
                        },
                    );
                    if percent.is_some() {
                        break;
                    }
                } else {
                    trace::record(
                        target.hid()?,
                        BackendId::StandardHid,
                        "input-report",
                        0x0620,
                        cap.ReportID,
                        target.hid()?.input_len as usize,
                        0,
                        started,
                        trace::Outcome::NoReply,
                    );
                }
            }
            if percent.is_none() && !caps.is_empty() {
                if let Ok(mut device) = crate::hid::HidDevice::open_read_only(target.hid()?) {
                    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(80);
                    while let Some(left) =
                        deadline.checked_duration_since(std::time::Instant::now())
                    {
                        let Some(mut report) = device.read_report(left.as_millis().max(1) as u32)
                        else {
                            break;
                        };
                        percent = caps
                            .iter()
                            .find_map(|cap| descriptor.percent(0, cap, &mut report));
                        if percent.is_some() {
                            break;
                        }
                    }
                }
            }
        }
        if target_for(interface, usb_group(interface).as_deref()).key != target.key {
            return Err("HID 设备身份在读取期间改变".into());
        }
        complete_read(
            &mut cache().lock().unwrap_or_else(|error| error.into_inner()),
            &lease,
            target,
            percent,
            Instant::now(),
        )
    }
}
