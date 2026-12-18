//! MT560 24AE:1872: passive Telink8273 Input BB, never a BA command.
//! The official protocol establishes fields, not report cadence or RF freshness.
use super::*;
use crate::{hid::HidDevice, win32::*};
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};
use winapi::{
    shared::hidpi::HIDP_VALUE_CAPS,
    um::cfgmgr32::{CM_Get_Device_IDW, CM_Get_Parent, CM_Locate_DevNodeW},
};

pub struct RapooMt560;
const REPORT: u8 = 0xbb;
const MAX_BATCH: usize = 32;
const SAMPLE_LIFETIME: Duration = Duration::from_secs(120);
const FIRST_WAIT: Duration = Duration::from_secs(2);
const SILENT_REOPEN: Duration = Duration::from_secs(30);
const REOPEN_BACKOFF: Duration = Duration::from_secs(2);
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x24ae && i.product_id == 0x1872 && i.usage_page == 0xff00 && i.usage == 0x0e
}

fn device_instance(i: &HidInterface) -> Option<String> {
    if !management(i) {
        return None;
    }
    let path = i.path.to_ascii_lowercase();
    let parts: Vec<_> = path.split('#').collect();
    if parts.len() != 4
        || parts[0] != r"\\?\hid"
        || parts[2].is_empty()
        || parts[3].is_empty()
        || path.contains('\0')
        || parts[1].contains('\\')
        || parts[2].contains('\\')
    {
        return None;
    }
    let fields: Vec<_> = parts[1].split('&').collect();
    for required in ["vid_24ae", "pid_1872"] {
        if fields.iter().filter(|field| **field == required).count() != 1 {
            return None;
        }
    }
    if fields
        .iter()
        .filter(|field| field.starts_with("vid_"))
        .count()
        != 1
        || fields
            .iter()
            .filter(|field| field.starts_with("pid_"))
            .count()
            != 1
    {
        return None;
    }
    for prefix in ["mi_", "col"] {
        let indices: Vec<_> = fields
            .iter()
            .filter_map(|field| field.strip_prefix(prefix))
            .collect();
        if indices.len() > 1
            || indices
                .iter()
                .any(|index| index.len() != 2 || !index.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return None;
        }
    }
    Some(format!("hid\\{}\\{}", parts[1], parts[2]))
}

fn physical_parent(name: &str) -> bool {
    let parts: Vec<_> = name.split('\\').collect();
    if parts.len() != 3 || parts[0] != "usb" || parts[2].is_empty() {
        return false;
    }
    let fields: Vec<_> = parts[1].split('&').collect();
    fields.len() == 2 && fields.contains(&"vid_24ae") && fields.contains(&"pid_1872")
}

fn usb_parent(i: &HidInterface) -> Option<String> {
    let mut instance = to_wide(&device_instance(i)?);
    let mut node = 0;
    if unsafe { CM_Locate_DevNodeW(&mut node, instance.as_mut_ptr(), 0) } != 0 {
        return None;
    }
    for _ in 0..8 {
        let mut parent = 0;
        if unsafe { CM_Get_Parent(&mut parent, node, 0) } != 0 {
            return None;
        }
        let mut buffer = [0u16; 512];
        if unsafe { CM_Get_Device_IDW(parent, buffer.as_mut_ptr(), buffer.len() as u32, 0) } != 0 {
            return None;
        }
        let length = buffer.iter().position(|c| *c == 0)?;
        let name = String::from_utf16(&buffer[..length])
            .ok()?
            .to_ascii_lowercase();
        if physical_parent(&name) {
            return Some(name);
        }
        node = parent;
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct InputLayout {
    capacity: u16,
    status_bytes: u16,
}

fn input_layout(fields: &[HIDP_VALUE_CAPS], capacity: u16) -> Option<InputLayout> {
    if !(7..=4096).contains(&capacity) || fields.is_empty() || fields.len() > 32 {
        return None;
    }
    let mut lengths = BTreeMap::new();
    for field in fields {
        let length = field.ReportCount.checked_add(1)?;
        if field.IsAlias != 0
            || field.BitSize != 8
            || field.ReportCount == 0
            || ![0xba, REPORT].contains(&field.ReportID)
            || length > capacity
            || lengths.insert(field.ReportID, length).is_some()
        {
            return None;
        }
    }
    let status_bytes = *lengths.get(&REPORT)?;
    (status_bytes >= 7 && lengths.values().copied().max() == Some(capacity)).then_some(
        InputLayout {
            capacity,
            status_bytes,
        },
    )
}

// Access zero reads metadata only, never an input/output stream. The BB length
// must be proven separately because the BA control report may be longer.
struct InputDescriptor {
    api: HidApi,
    handle: Handle,
    data: *mut core::ffi::c_void,
}

impl Drop for InputDescriptor {
    fn drop(&mut self) {
        unsafe {
            (self.api.free_preparsed_data)(self.data);
            CloseHandle(self.handle);
        }
    }
}

fn prove_input(api: &HidApi, i: &HidInterface) -> Option<InputLayout> {
    if !management(i) || device_instance(i).is_none() || !(7..=4096).contains(&i.input_len) {
        return None;
    }
    let path = to_wide(&i.path);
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
        return None;
    }
    let mut data = core::ptr::null_mut();
    if unsafe { (api.get_preparsed_data)(handle, &mut data) } == 0 {
        unsafe {
            CloseHandle(handle);
        }
        return None;
    }
    let descriptor = InputDescriptor {
        api: *api,
        handle,
        data,
    };
    let mut caps = HidpCaps::default();
    if unsafe { (api.get_caps)(descriptor.data, &mut caps) } < 0
        || caps.usage_page != i.usage_page
        || caps.usage != i.usage
        || caps.input_report_byte_length != i.input_len
        || caps.number_input_button_caps != 0
        || !(1..=32).contains(&caps.number_input_value_caps)
    {
        return None;
    }
    let count = caps.number_input_value_caps;
    let mut fields: Vec<HIDP_VALUE_CAPS> =
        (0..count).map(|_| unsafe { core::mem::zeroed() }).collect();
    let mut returned = count;
    if unsafe { (api.get_value_caps)(0, fields.as_mut_ptr(), &mut returned, descriptor.data) } < 0
        || returned != count
    {
        return None;
    }
    input_layout(&fields, caps.input_report_byte_length)
}

fn select_with(
    interfaces: &[HidInterface],
    mut parent: impl FnMut(&HidInterface) -> Option<String>,
    mut proof: impl FnMut(&HidInterface) -> Option<InputLayout>,
) -> Vec<(&HidInterface, String, InputLayout)> {
    let mut groups: BTreeMap<String, Vec<&HidInterface>> = BTreeMap::new();
    for i in interfaces.iter().filter(|i| management(i)) {
        let Some(key) = parent(i).filter(|key| physical_parent(key)) else {
            return Vec::new();
        };
        groups.entry(key).or_default().push(i);
    }
    let mut result = Vec::new();
    for (parent, members) in groups {
        let [i] = members.as_slice() else {
            continue;
        };
        if device_instance(i).is_none() {
            continue;
        }
        if let Some(layout) = proof(i) {
            if layout.capacity == i.input_len
                && (7..=layout.capacity).contains(&layout.status_bytes)
            {
                result.push((*i, parent, layout));
            }
        }
    }
    result
}

fn target(i: &HidInterface, parent: &str) -> Target {
    let mut t = Target::new(BackendId::RapooMt560, i, 0);
    t.key = crate::device::stable_key(&format!("rapoo-mt560:{parent}"));
    t.name = "Rapoo MT560".into();
    t.family = DeviceFamily::Mouse;
    t
}

fn percent(frame: &[u8], layout: InputLayout) -> Option<u8> {
    if !(7..=layout.capacity).contains(&layout.status_bytes)
        || (frame.len() != usize::from(layout.status_bytes)
            && frame.len() != usize::from(layout.capacity))
        || frame[..2] != [REPORT, 0xb0]
        || frame[5] != 1
        || frame[6] > 100
    {
        return None;
    }
    // ReadFile can pad a shorter BB report to the collection's maximum input
    // capacity. Its descriptor-proven body remains the only status data; BA's
    // longer capacity does not authorize arbitrary partial or oversized frames.
    // Byte 2 is an uninterpreted mode, 3/4 are CPI, and flag 0 means invalid
    // battery. None of these fields proves charging or a disconnected mouse.
    Some(frame[6])
}

#[derive(Clone, Copy, Debug)]
struct Sample {
    received: Instant,
    percent: u8,
    bytes: usize,
}

#[derive(Default)]
struct ReaderState {
    sample: Option<Sample>,
    failed: bool,
}

impl ReaderState {
    fn recent(&self, now: Instant) -> Option<Sample> {
        if self.failed {
            return None;
        }
        self.sample
            .filter(|sample| now.saturating_duration_since(sample.received) < SAMPLE_LIFETIME)
    }
}

// Keep a saturated batch's newest sample until a later read observes an empty
// queue. It retains its original receipt time across batches and idle waits.
#[derive(Default)]
struct Queue {
    newest: Option<Sample>,
}

impl Queue {
    fn observed(&mut self, frame: &[u8], layout: InputLayout, received: Instant) {
        if let Some(percent) = percent(frame, layout) {
            self.newest = Some(Sample {
                received,
                percent,
                bytes: frame.len(),
            });
        }
    }

    fn empty(&mut self) -> Option<Sample> {
        self.newest.take()
    }
}

enum Batch {
    Empty(Option<Sample>),
    Saturated,
}

fn drain_batch(
    first: Vec<u8>,
    layout: InputLayout,
    queue: &mut Queue,
    mut next: impl FnMut() -> Option<Vec<u8>>,
) -> Batch {
    let mut frame = first;
    for index in 0..MAX_BATCH {
        queue.observed(&frame, layout, Instant::now());
        if index + 1 == MAX_BATCH {
            return Batch::Saturated;
        }
        match next() {
            Some(following) => frame = following,
            None => return Batch::Empty(queue.empty()),
        }
    }
    unreachable!()
}

fn reopen_due(last_input: Instant, now: Instant, read_elapsed: Duration) -> bool {
    read_elapsed < Duration::from_millis(100)
        || now.saturating_duration_since(last_input) >= SILENT_REOPEN
}

struct Reader {
    parent: String,
    layout: InputLayout,
    state: Mutex<ReaderState>,
    changed: Condvar,
    stop: AtomicBool,
}

impl Reader {
    fn halt(&self) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        self.stop.store(true, Ordering::Release);
        state.failed = true;
        self.changed.notify_all();
    }

    fn publish(&self, sample: Sample) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        // Halt and publication use the same lock. A stale worker cannot pass
        // this check and overwrite a stopped session after topology changes.
        if self.stop.load(Ordering::Acquire) || state.failed {
            return false;
        }
        state.sample = Some(sample);
        self.changed.notify_all();
        true
    }

    fn pause(&self, duration: Duration) {
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        drop(
            self.changed
                .wait_timeout_while(state, duration, |_| !self.stop.load(Ordering::Acquire))
                .unwrap_or_else(|p| p.into_inner()),
        );
    }
}

static READERS: OnceLock<Mutex<BTreeMap<String, Arc<Reader>>>> = OnceLock::new();

fn readers() -> &'static Mutex<BTreeMap<String, Arc<Reader>>> {
    READERS.get_or_init(Default::default)
}

fn retain_proven(candidates: &[(&HidInterface, String, InputLayout)]) {
    readers()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .retain(|path, reader| {
            let keep = candidates.iter().any(|(i, parent, layout)| {
                i.path.eq_ignore_ascii_case(path)
                    && *parent == reader.parent
                    && *layout == reader.layout
            });
            if !keep {
                reader.halt();
            }
            keep
        });
}

fn reader(
    api: &HidApi,
    i: &HidInterface,
    parent: &str,
    layout: InputLayout,
) -> (Arc<Reader>, bool) {
    let key = i.path.to_ascii_lowercase();
    let mut sessions = readers().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(existing) = sessions.get(&key) {
        if existing.parent == parent
            && existing.layout == layout
            && !existing
                .state
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .failed
        {
            return (Arc::clone(existing), false);
        }
        existing.halt();
    }
    let session = Arc::new(Reader {
        parent: parent.into(),
        layout,
        state: Mutex::new(ReaderState::default()),
        changed: Condvar::new(),
        stop: AtomicBool::new(false),
    });
    sessions.insert(key, Arc::clone(&session));
    let worker = Arc::clone(&session);
    let api = *api;
    let i = i.clone();
    let spawned = std::thread::Builder::new()
        .name("rapoo-mt560-input".into())
        .spawn(move || {
            let mut attempted = false;
            while !worker.stop.load(Ordering::Acquire) {
                if attempted {
                    worker.pause(REOPEN_BACKOFF);
                    if worker.stop.load(Ordering::Acquire) {
                        break;
                    }
                }
                attempted = true;
                let started = Instant::now();
                // Every open, including recovery opens, must still refer to the
                // unique, descriptor-proven management collection of this parent.
                let interfaces = match crate::hid::enumerate_all_report(&api) {
                    Ok(report) => report.interfaces,
                    Err(_) => continue,
                };
                let candidates = select_with(&interfaces, usb_parent, |i| prove_input(&api, i));
                let current = candidates
                    .iter()
                    .find(|(candidate, parent, candidate_layout)| {
                        candidate.path.eq_ignore_ascii_case(&i.path)
                            && *parent == worker.parent
                            && *candidate_layout == layout
                    });
                let Some((current, _, _)) = current else {
                    worker.halt();
                    break;
                };
                if worker.stop.load(Ordering::Acquire) {
                    break;
                }
                let mut input = match HidDevice::open_read_only(current) {
                    Ok(input) => input,
                    Err(_) => {
                        trace::record(
                            &i,
                            BackendId::RapooMt560,
                            "open-input",
                            0,
                            REPORT,
                            0,
                            0,
                            started,
                            trace::Outcome::NoReply,
                        );
                        continue;
                    }
                };
                let mut last_input = Instant::now();
                let mut queue = Queue::default();
                while !worker.stop.load(Ordering::Acquire) {
                    let started = Instant::now();
                    let frame = input.read_report(400);
                    if worker.stop.load(Ordering::Acquire) {
                        break;
                    }
                    let Some(frame) = frame else {
                        // Do not publish a queued candidate on an immediate native
                        // failure. A normal idle wait confirms the queue drained.
                        if started.elapsed() >= Duration::from_millis(100) {
                            if let Some(sample) = queue.empty() {
                                publish(&worker, &i, sample, started);
                            }
                        }
                        if reopen_due(last_input, Instant::now(), started.elapsed()) {
                            break;
                        }
                        continue;
                    };
                    last_input = Instant::now();
                    match drain_batch(frame, layout, &mut queue, || {
                        if worker.stop.load(Ordering::Acquire) {
                            None
                        } else {
                            input.read_report(0)
                        }
                    }) {
                        Batch::Empty(Some(sample)) => {
                            publish(&worker, &i, sample, started);
                        }
                        Batch::Saturated => worker.pause(Duration::from_millis(2)),
                        Batch::Empty(None) => (),
                    }
                }
                // The input handle is dropped before the recovery delay. Opening
                // another handle does not renew the stored battery timestamp.
            }
        });
    if spawned.is_err() {
        session
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .failed = true;
        session.changed.notify_all();
    }
    (session, true)
}

fn publish(worker: &Reader, i: &HidInterface, sample: Sample, started: Instant) {
    if worker.publish(sample) {
        trace::record(
            i,
            BackendId::RapooMt560,
            "receive-battery",
            0,
            REPORT,
            0,
            sample.bytes,
            started,
            trace::Outcome::Ok,
        );
    }
}

fn snapshot(t: &Target, sample: Sample) -> Snapshot {
    let mut target = t.clone();
    target.verified_identity = true;
    Snapshot {
        target,
        battery: Some(Battery {
            percent: Some(sample.percent),
            charging: None,
            estimated_percent: None,
            voltage_mv: None,
            approximate: false,
            level: None,
        }),
        battery_at: Some(sample.received),
        battery_unavailable: false,
        connected: true,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    }
}

impl DeviceBackend for RapooMt560 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        let candidates = select_with(interfaces, usb_parent, |i| prove_input(api, i));
        retain_proven(&candidates);
        Ok(candidates
            .into_iter()
            .map(|(i, parent, _)| target(i, &parent))
            .collect())
    }

    fn read(&self, api: &HidApi, t: &Target, _: bool) -> Result<Snapshot, String> {
        if t.backend != BackendId::RapooMt560 {
            return Err(UNAVAILABLE.into());
        }
        let interfaces = crate::hid::enumerate_all_report(api)?.interfaces;
        let candidates = select_with(&interfaces, usb_parent, |i| prove_input(api, i));
        retain_proven(&candidates);
        let (i, parent, layout) = candidates
            .into_iter()
            .find(|(i, _, _)| {
                t.hid()
                    .is_ok_and(|original| i.path.eq_ignore_ascii_case(&original.path))
            })
            .ok_or(UNAVAILABLE)?;
        let current = target(i, &parent);
        if current.key != t.key {
            return Err(UNAVAILABLE.into());
        }
        let (reader, first) = reader(api, i, &parent, layout);
        let state = reader.state.lock().unwrap_or_else(|p| p.into_inner());
        let wait = if first { FIRST_WAIT } else { Duration::ZERO };
        let (state, _) = reader
            .changed
            .wait_timeout_while(state, wait, |state| {
                !state.failed && state.recent(Instant::now()).is_none()
            })
            .unwrap_or_else(|p| p.into_inner());
        let sample = state.recent(Instant::now()).ok_or(UNAVAILABLE)?;
        Ok(snapshot(&current, sample))
    }
}
