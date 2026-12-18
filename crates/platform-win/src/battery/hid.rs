//! Enumerate HID collections once. Identify by descriptor before requesting
//! read/write access. Never try a sequence of unrelated vendor commands.
mod gamepad;
mod logitech;
mod passive;
mod profiles;
mod standard;

use super::{Batch, Device, Issue, Kind, Level, io::Channel, mchose, pnp};
use std::{
    collections::BTreeMap,
    fs::File,
    os::windows::io::AsRawHandle,
    sync::Mutex,
    time::{Duration, Instant},
};
use windows_sys::Win32::Devices::HumanInterfaceDevice::*;

pub(super) struct Descriptor(PHIDP_PREPARSED_DATA);
impl Drop for Descriptor {
    fn drop(&mut self) {
        unsafe {
            HidD_FreePreparsedData(self.0);
        }
    }
}

impl Descriptor {
    pub(super) fn supports(&self, ty: HIDP_REPORT_TYPE, id: u8, len: u16) -> bool {
        let mut bytes = [0u8; 1024];
        (1..=1024).contains(&len)
            && unsafe {
                HidP_InitializeReportForID(ty, id, self.0, bytes.as_mut_ptr(), len.into())
                    == HIDP_STATUS_SUCCESS
            }
    }
}

pub(super) struct Interface {
    pub(super) vid: u16,
    pub(super) pid: u16,
    pub(super) caps: HIDP_CAPS,
    pub(super) descriptor: Descriptor,
}

fn ids(file: &File) -> Option<(u16, u16)> {
    let mut attrs = HIDD_ATTRIBUTES {
        Size: size_of::<HIDD_ATTRIBUTES>() as u32,
        ..Default::default()
    };
    unsafe { HidD_GetAttributes(file.as_raw_handle(), &mut attrs) }
        .then_some((attrs.VendorID, attrs.ProductID))
}

impl Interface {
    fn inspect(file: &File) -> Option<Self> {
        let (vid, pid) = ids(file)?;
        let mut raw = 0;
        if !unsafe { HidD_GetPreparsedData(file.as_raw_handle(), &mut raw) } {
            return None;
        }
        let descriptor = Descriptor(raw);
        let mut caps = HIDP_CAPS::default();
        (unsafe { HidP_GetCaps(raw, &mut caps) } == HIDP_STATUS_SUCCESS).then_some(Self {
            vid,
            pid,
            caps,
            descriptor,
        })
    }

    fn pair(&self, length: u16, id: u8) -> bool {
        self.caps.InputReportByteLength == length
            && self.caps.OutputReportByteLength == length
            && self.descriptor.supports(HidP_Input, id, length)
            && self.descriptor.supports(HidP_Output, id, length)
    }

    fn feature(&self, length: u16, id: u8) -> bool {
        self.caps.FeatureReportByteLength == length
            && self.descriptor.supports(HidP_Feature, id, length)
    }
}

fn product(file: &File) -> String {
    let mut buf = [0u16; 128];
    if !unsafe {
        HidD_GetProductString(
            file.as_raw_handle(),
            buf.as_mut_ptr().cast(),
            size_of_val(&buf) as u32,
        )
    } {
        return String::new();
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
        .trim()
        .replace(char::is_control, "")
}

enum Route {
    Standard(standard::Strength),
    Mchose(mchose::Protocol),
    Vendor(profiles::Profile),
    Logitech(u8),
    Gamepad(gamepad::Model),
    Passive(passive::Model),
}

impl Route {
    fn select(i: &Interface, instance: &str) -> Option<Self> {
        // Only use private receiver protocols on USB HID collections.
        if instance.starts_with("HID\\VID_") {
            if let Some(p) = mchose::identify(i, instance) {
                return Some(Self::Mchose(p));
            }
            if let Some(p) = profiles::identify(i, instance) {
                return Some(Self::Vendor(p));
            }
        }
        if (instance.starts_with("HID\\VID_") || i.caps.UsagePage == 0xff43)
            && let Some(id) = logitech::identify(i)
        {
            return Some(Self::Logitech(id));
        }
        if let Some(model) = passive::identify(i, instance) {
            return Some(Self::Passive(model));
        }
        if let Some(pad) = gamepad::identify(i) {
            return Some(Self::Gamepad(pad));
        }
        standard::identify(i).map(Self::Standard)
    }

    fn priority(&self) -> u8 {
        match self {
            Self::Standard(_) => 0,
            Self::Logitech(0x10) => 1,
            _ => 2,
        }
    }
}

struct Job {
    route: Route,
    interface: Interface,
    metadata: File,
    path: String,
    instance: String,
    container: Option<[u8; 16]>,
}

#[derive(Default)]
struct Group {
    priority: u8,
    specific: Option<Job>,
    standard: Option<Job>,
}

impl Group {
    fn add(&mut self, job: Job) {
        let priority = job.route.priority();
        if priority == 0 {
            self.standard.get_or_insert(job);
        } else if priority > self.priority {
            self.priority = priority;
            self.specific = Some(job);
        } else if priority == self.priority {
            // Ambiguous private interfaces must not receive any queries.
            self.specific = None;
        }
    }

    fn run(self, end: Instant, publish: &(dyn Fn(&[Device]) + Sync)) -> Vec<Device> {
        let devices = self
            .specific
            .and_then(|job| job.run(end, publish))
            .unwrap_or_default();
        // A declared standard battery field is a safe fallback. Do not try
        // another vendor's commands when a private protocol did not answer.
        if devices.iter().all(|d| matches!(d.level, Level::Unknown))
            && Instant::now() < end
            && let Some(fallback) = self.standard.and_then(|job| job.run(end, publish))
        {
            return fallback;
        }
        if devices
            .first()
            .is_some_and(|d| matches!(d.level, Level::Unknown))
            && Instant::now() < end
        {
            publish(&devices);
        }
        devices
    }
}

impl Job {
    fn run(self, end: Instant, publish: &(dyn Fn(&[Device]) + Sync)) -> Option<Vec<Device>> {
        let Self {
            route,
            interface: i,
            metadata,
            path,
            instance,
            container,
        } = self;
        let budget = match route {
            Route::Logitech(_) => 600,
            Route::Mchose(_) => 320,
            Route::Vendor(_) => 200,
            _ => 120,
        };
        let deadline = end.min(Instant::now() + Duration::from_millis(budget));
        let name = if matches!(route, Route::Gamepad(_)) {
            String::new()
        } else {
            product(&metadata)
        };
        let file = match route {
            Route::Standard(_) => metadata,
            Route::Vendor(p) if p.feature_only() => metadata,
            Route::Gamepad(_) | Route::Passive(_) => pnp::open_hid(&path, true, false)?,
            _ => pnp::open(&path)?,
        };
        if ids(&file)? != (i.vid, i.pid) || Instant::now() >= deadline {
            return None;
        }
        let mut ch = Channel {
            file,
            input: i.caps.InputReportByteLength.into(),
            output: i.caps.OutputReportByteLength.into(),
            deadline,
        };
        let mut devices = Vec::new();
        let mut emit = |mut device: Device| {
            device.container = container;
            if !matches!(device.level, Level::Unknown) && Instant::now() < end {
                publish(std::slice::from_ref(&device));
            }
            devices.push(device);
        };
        match route {
            Route::Mchose(p) => emit(p.read(&ch, i.pid, &instance, name)?),
            Route::Vendor(p) => emit(p.read(&ch, i.pid, name)?),
            Route::Gamepad(pad) => emit(pad.read(&ch)?),
            Route::Passive(p) => emit(p.read(&ch, name)?),
            Route::Logitech(id) => logitech::read(
                &mut ch,
                id,
                i.pid,
                name,
                i.caps.UsagePage == 0xff43,
                &mut emit,
            ),
            Route::Standard(strength) => emit(strength.read(&ch, &i, name, &instance)?),
        }
        Some(devices)
    }
}

pub(super) fn read(deadline: Instant, publish: &(dyn Fn(&[Device]) + Sync)) -> Batch {
    let mut result = Batch::default();
    let Some(paths) = pnp::paths(&GUID_DEVINTERFACE_HID, None) else {
        result.issue = Some(Issue::Incomplete);
        return result;
    };
    let mut groups = BTreeMap::new();
    for path in paths {
        if Instant::now() >= deadline || groups.len() >= 32 {
            result.issue = Some(Issue::Incomplete);
            break;
        }
        let Some(metadata) = pnp::open_hid(&path, false, false) else {
            continue;
        };
        let Some(i) = Interface::inspect(&metadata) else {
            continue;
        };
        let Some(id) = pnp::interface_instance(&path) else {
            continue;
        };
        let instance = id.to_ascii_uppercase();
        let Some(route) = Route::select(&i, &instance) else {
            continue;
        };
        let container = pnp::locate(&id).and_then(pnp::container);
        let key = container.ok_or(id);
        groups.entry(key).or_insert_with(Group::default).add(Job {
            route,
            interface: i,
            metadata,
            path,
            instance,
            container,
        });
    }
    if groups
        .values()
        .any(|g| g.priority > 0 && g.specific.is_none())
    {
        result.issue = Some(Issue::Incomplete);
    }
    let jobs = groups
        .into_values()
        .filter(|g| g.specific.is_some() || g.standard.is_some())
        .collect::<Vec<_>>();
    let extra = jobs.len().saturating_sub(1).min(2);
    let queue = Mutex::new(jobs);
    let work = || {
        let mut devices = Vec::new();
        while Instant::now() < deadline {
            let Some(job) = queue.lock().unwrap().pop() else {
                break;
            };
            devices.extend(job.run(deadline, publish));
        }
        devices
    };
    // At most two short-lived helpers, and only for independent receivers.
    std::thread::scope(|scope| {
        let helpers: Vec<_> = (0..extra)
            .filter_map(|_| std::thread::Builder::new().spawn_scoped(scope, &work).ok())
            .collect();
        result.devices = work();
        for handle in helpers {
            match handle.join() {
                Ok(devices) => result.devices.extend(devices),
                Err(_) => result.issue = Some(Issue::Incomplete),
            }
        }
    });
    if !queue.into_inner().unwrap().is_empty() {
        result.issue = Some(Issue::Incomplete);
    }
    result.devices.sort_by(|a, b| a.name.cmp(&b.name));
    result
}
