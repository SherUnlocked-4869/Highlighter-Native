//! GPL-3.0-only. One bounded snapshot, no shell commands, settings, tray or disk cache.
//! See README.md for the two upstream revisions and local changes.
use backends::{BackendId, Snapshot, Target};
use catalog::{Entry, Query};
use device::DeviceFamily;
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    io::{self, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    thread,
    time::{Duration, Instant},
};

// Private upstream modules retain some shared representations for non-battery fields.
#[allow(dead_code, unused_imports, unused_variables)]
mod backends;
mod catalog;
#[allow(dead_code, unused_imports)]
mod device;
#[allow(dead_code)]
mod devices;
#[allow(dead_code, unused_imports, unused_variables, unused_mut)]
mod hid;
#[allow(dead_code, unused_imports)]
mod proto;
#[allow(dead_code)]
mod snapshot;
#[allow(dead_code)]
mod win32;

// Upstream error strings never cross the pipe. No diagnostic captures or logs.
#[macro_export]
macro_rules! tr {
    ($message:expr) => {
        $message
    };
}
#[macro_export]
macro_rules! trf { ($($arg:tt)*) => { format!($($arg)*) }; }
mod i18n {
    pub fn english() -> bool {
        false
    }
    pub fn translate(s: &str) -> &str {
        s
    }
}
mod capture {
    pub fn record(_: &str, _: &str, _: &[u8], _: bool) {}
}
type Id = [u8; 16];

struct Device {
    name: String,
    kind: &'static str,
    level: u8,
    estimated: bool,
}

fn reading(snapshot: &Snapshot) -> Option<Device> {
    if !snapshot.connected || snapshot.battery_unavailable {
        return None;
    }
    let battery = snapshot.battery.as_ref()?;
    let percent = battery.display_percent()?;
    let t = &snapshot.target;
    let name = if t.name.trim().is_empty() {
        t.backend.name().to_string()
    } else {
        t.name.clone()
    };
    let kind = match t.family {
        DeviceFamily::Keyboard => "keyboard",
        DeviceFamily::Mouse => "mouse",
        DeviceFamily::Gamepad => "pad",
        _ if name.contains("音箱") || name.to_ascii_lowercase().contains("speaker") => "speaker",
        _ if name.contains("麦克风") || name.to_ascii_lowercase().contains("microphone") => {
            "mic"
        }
        DeviceFamily::Headset => "audio",
        _ => "other",
    };
    Some(Device {
        name,
        kind,
        level: percent.value,
        estimated: percent.approximate,
    })
}

fn id_text(id: Option<Id>) -> String {
    id.map(|bytes| format!("{:032x}", u128::from_le_bytes(bytes)))
        .unwrap_or_default()
}

fn emit(source: char, id: Option<Id>, route: usize, d: Device) {
    // Fields are bounded and may not inject tabs or lines into a later result.
    let name: String = d
        .name
        .chars()
        .filter(|c| !c.is_control())
        .take(96)
        .collect();
    if name.trim().is_empty() {
        return;
    }
    let mut pipe = io::stdout().lock();
    let _ = writeln!(
        pipe,
        "{}\t{}\t{}\t{}\t{}\t{}\t{}",
        source,
        id_text(id),
        route,
        d.kind,
        d.level,
        u8::from(d.estimated),
        name.trim()
    );
    let _ = pipe.flush();
}

fn bluetooth() {
    let Ok(poll) = backends::bluetooth::poll() else {
        return;
    };
    for s in poll.snapshots {
        let Some(d) = reading(&s) else {
            continue;
        };
        let id = s.target.hid().ok().and_then(|i| {
            let mut bytes = u128::from_str_radix(&i.serial.replace('-', ""), 16)
                .ok()?
                .to_be_bytes();
            bytes[..4].reverse();
            bytes[4..6].reverse();
            bytes[6..8].reverse();
            Some(bytes)
        });
        emit('b', id, 0, d);
    }
}

#[derive(Default)]
struct Group {
    id: Option<Id>,
    entries: Vec<&'static Entry>,
    targets: Vec<Target>,
}

const EXACT: usize = 201;
const FAMILY: usize = 202;
const HID_PLUS: usize = 203;
const STANDARD: usize = 204;
fn route(b: BackendId) -> usize {
    b as usize + 1
}

fn discover() -> Result<VecDeque<Group>, String> {
    let scan = catalog::get();
    if !scan.complete {
        INCOMPLETE.store(true, Ordering::Relaxed);
    }
    let mut groups = BTreeMap::<u32, Group>::new();
    let mut paths = BTreeMap::new();
    let mut physical = BTreeMap::new();
    for e in &scan.entries {
        let id = catalog::container(e.node);
        let group = id
            .map(|id| *physical.entry(id).or_insert(e.group))
            .unwrap_or(e.group);
        let g = groups.entry(group).or_default();
        g.id = g.id.or(id);
        g.entries.push(e);
        paths.insert(e.interface.path.to_ascii_lowercase(), group);
    }
    let api = win32::HidApi::load()?;
    let interfaces = catalog::report(|_, _| {})?.interfaces;
    for backend in backends::ADDITIONAL_BACKENDS {
        if matches!(
            backend,
            BackendId::XInput | BackendId::Bluetooth | BackendId::RogKeyboard
        ) {
            continue;
        }
        let Ok(targets) = backends::provider(backend).discover(&api, &interfaces) else {
            continue;
        };
        for t in targets {
            let Ok(i) = t.hid() else {
                continue;
            };
            if let Some(group) = paths
                .get(&i.path.to_ascii_lowercase())
                .and_then(|g| groups.get_mut(g))
            {
                group.targets.push(t);
            }
        }
    }
    let mut queue: Vec<_> = groups.into_values().collect();
    queue.sort_by_key(|g| {
        if g.targets.iter().any(|t| t.backend == BackendId::BarracudaX) {
            0
        } else if !g.targets.is_empty() {
            1
        } else {
            2
        }
    });
    Ok(queue.into())
}

static INCOMPLETE: AtomicBool = AtomicBool::new(false);

fn read_group(mut g: Group, deadline: Instant, hints: &str) {
    if Instant::now() >= deadline {
        INCOMPLETE.store(true, Ordering::Relaxed);
        return;
    }
    // Pairing queries can block on a sleeping OMNI receiver. Do them on its
    // own worker only, so even the discovery of unrelated devices can finish.
    if g.entries
        .iter()
        .any(|e| !e.restricted && e.interface.vendor_id == hid::VID_ASUS)
    {
        if let Ok(api) = win32::HidApi::load() {
            let local: Vec<_> = g
                .entries
                .iter()
                .filter(|e| !e.restricted)
                .map(|e| e.interface.clone())
                .collect();
            for b in [BackendId::RogKeyboard, BackendId::Rog] {
                if let Ok(targets) = backends::provider(b).discover(&api, &local) {
                    g.targets.extend(targets.into_iter().filter(|t| {
                        t.hid().is_ok_and(|i| {
                            local
                                .iter()
                                .any(|other| other.path.eq_ignore_ascii_case(&i.path))
                        })
                    }));
                }
            }
        }
    }
    let id = id_text(g.id);
    let hint = hints
        .split(',')
        .filter_map(|e| e.split_once('='))
        .find(|(key, _)| !id.is_empty() && *key == id)
        .and_then(|(_, v)| v.parse::<usize>().ok());
    let mut routes = Vec::new();
    for t in &g.targets {
        let b = t.backend;
        if !matches!(b, BackendId::ReadonlyTable | BackendId::StandardHid)
            && !routes.contains(&route(b))
        {
            routes.push(route(b));
        }
    }
    if g.entries.iter().any(|e| e.interface.vendor_id == 0x046d) {
        routes.push(HID_PLUS);
    }
    routes.extend([
        EXACT,
        route(BackendId::ReadonlyTable),
        FAMILY,
        route(BackendId::StandardHid),
        STANDARD,
    ]);
    // A cached route only changes ordering. Always match current descriptors again.
    if let Some(pos) = routes.iter().position(|&r| Some(r) == hint) {
        routes[..=pos].rotate_right(1);
    }
    let mut omni = false;
    for r in routes {
        if omni && r != route(BackendId::Rog) && r != route(BackendId::RogKeyboard) {
            continue;
        }
        if Instant::now() >= deadline {
            INCOMPLETE.store(true, Ordering::Relaxed);
            return;
        }
        let mut sent = false;
        if matches!(r, EXACT | FAMILY | HID_PLUS | STANDARD) {
            let mode = match r {
                EXACT => Query::Exact,
                FAMILY => Query::Family,
                STANDARD => Query::Standard,
                _ => Query::HidPlus,
            };
            for e in &g.entries {
                if Instant::now() >= deadline {
                    INCOMPLETE.store(true, Ordering::Relaxed);
                    return;
                }
                for d in catalog::query(e.index, mode, &e.interface.product) {
                    emit('h', g.id, r, d);
                    sent = true;
                }
                if sent || r == HID_PLUS {
                    break;
                }
            }
        } else {
            let mut seen = HashSet::new();
            for t in g.targets.iter().filter(|t| route(t.backend) == r) {
                if Instant::now() >= deadline {
                    INCOMPLETE.store(true, Ordering::Relaxed);
                    return;
                }
                if t.backend == BackendId::BarracudaX
                    && deadline.saturating_duration_since(Instant::now())
                        < Duration::from_millis(800)
                {
                    INCOMPLETE.store(true, Ordering::Relaxed);
                    continue;
                }
                let Ok(sample) = backends::read_target(t, false) else {
                    continue;
                };
                let Some(d) = reading(&sample) else {
                    continue;
                };
                let slot = (sample.target.key, sample.target.address);
                if seen.insert(slot) {
                    emit('h', g.id, r, d);
                    sent = true;
                }
            }
        }
        if sent && (r == route(BackendId::RogKeyboard) || r == route(BackendId::Rog)) {
            omni = true;
        } else if sent {
            return;
        }
    }
    if let Some(d) = gamepad(&g) {
        emit('h', g.id, 0, d);
    }
}

// Octans' fallback for Direwolf receivers. Never pair a slot by list order.
fn gamepad(group: &Group) -> Option<Device> {
    use windows::{Gaming::Input::RawGameController, Win32::System::WinRT::*};
    let mut pads = catalog::get()
        .entries
        .iter()
        .filter(|e| e.interface.usage_page == 1 && e.interface.usage == 5);
    let pad = pads.next()?;
    if pads.next().is_some() || !group.entries.iter().any(|e| e.index == pad.index) {
        return None;
    }
    let i = &pad.interface;
    if !matches!(
        (i.vendor_id, i.product_id),
        (0x04b5, 0x2413) | (0x045e, 0x028e)
    ) || i.path.to_ascii_lowercase().contains("bth")
        || (i.vendor_id == 0x045e
            && (i.input_len != 15
                || i.output_len != 0
                || i.feature_len != 0
                || !matches!(
                    i.product.to_ascii_lowercase().as_str(),
                    "controller (flydigi direwolf 3)"
                        | "controller (flydigi direwolf)"
                        | "controller (xbox 360 for windows controller)"
                )))
    {
        return None;
    }
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED).ok()?;
    }
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() };
        }
    }
    let _apartment = Apartment;
    let pads = RawGameController::RawGameControllers().ok()?;
    if pads.Size().ok()? != 1 {
        return None;
    }
    let raw = pads.GetAt(0).ok()?;
    if raw.HardwareVendorId().ok()? != i.vendor_id || raw.HardwareProductId().ok()? != i.product_id
    {
        return None;
    }
    let b = raw.TryGetBatteryReport().ok()?;
    let full = b.FullChargeCapacityInMilliwattHours().ok()?.Value().ok()?;
    let left = b.RemainingCapacityInMilliwattHours().ok()?.Value().ok()?;
    if !(1..=3).contains(&b.Status().ok()?.0)
        || full <= 0
        || !(0..=full).contains(&left)
        || (full == 1000
            && left == full
            && b.ChargeRateInMilliwatts()
                .and_then(|r| r.Value())
                .unwrap_or(0)
                == 0)
        || (i.vendor_id == 0x04b5 && left == 0)
    {
        return None;
    }
    Some(Device {
        name: i.product.clone(),
        kind: "pad",
        level: ((left as i64 * 100 + full as i64 / 2) / full as i64) as u8,
        estimated: false,
    })
}

fn main() {
    // Also stop if the parent exits unexpectedly while a vendor driver is blocked.
    thread::spawn(|| {
        thread::sleep(Duration::from_millis(1450));
        std::process::exit(2);
    });
    let deadline = Instant::now() + Duration::from_millis(1050);
    let hints = std::env::var("HL_BATTERY_ROUTES").unwrap_or_default();
    thread::scope(|s| {
        s.spawn(bluetooth);
        s.spawn(|| {
            for d in catalog::query(0, Query::Misiom, "Misiom") {
                emit('h', None, 0, d);
            }
        });
        let queue = match discover() {
            Ok(q) => Mutex::new(q),
            Err(_) => {
                INCOMPLETE.store(true, Ordering::Relaxed);
                return;
            }
        };
        thread::scope(|pool| {
            for _ in 0..3 {
                pool.spawn(|| loop {
                    let job = queue.lock().unwrap().pop_front();
                    let Some(g) = job else {
                        break;
                    };
                    read_group(g, deadline, &hints);
                });
            }
        });
    });
    if INCOMPLETE.load(Ordering::Relaxed) {
        std::process::exit(2);
    }
}
