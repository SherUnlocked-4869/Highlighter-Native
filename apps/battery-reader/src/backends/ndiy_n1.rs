//! NDIY-狂牙 N1 on the QMK/GearHub 2.4 GHz receiver.
//!
//! The vendor's public driver identifies the two N1 firmware revisions by
//! downstream device IDs and reads battery status from the receiver's
//! unnumbered Feature report. Only the status, temporary mouse-route select,
//! and model identification reports are used here; no settings are changed.
use super::descriptor::FeatureReportProof;
use super::feature::FeatureChannel;
use super::*;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

pub struct NdiyN1;

const VENDOR: u16 = 0x3151;
const RECEIVER: u16 = 0x5045;
const PRODUCT: &str = "2.4G Wireless Mouse";
const REPORT_BYTES: u16 = 65;
const IO_TIMEOUT_MS: u32 = 250;
const SUCCESS_INTERVAL: Duration = Duration::from_secs(60);
const OTHER_MOUSE_BACKOFF: Duration = Duration::from_secs(300);
const N1_VARIANTS: [u32; 2] = [3565, 3644];
const UNAVAILABLE: &str = "NDIY N1 接收器暂未返回有效电量，请唤醒鼠标并重试";

fn management(interface: &HidInterface) -> bool {
    if interface.vendor_id != VENDOR
        || interface.product_id != RECEIVER
        || interface.product != PRODUCT
        || interface.usage_page != 0xffff
        || interface.usage != 2
        || interface.input_len != 0
        || interface.output_len != 0
        || interface.feature_len != REPORT_BYTES
    {
        return false;
    }
    let path = interface.path.to_ascii_lowercase();
    let parts: Vec<_> = path.split('#').collect();
    if parts.len() != 4 || parts[0] != r"\\?\hid" || parts[2].is_empty() || parts[3].is_empty() {
        return false;
    }
    let fields: Vec<_> = parts[1].split('&').collect();
    ["vid_3151", "pid_5045", "mi_02"]
        .iter()
        .all(|required| fields.iter().filter(|field| **field == *required).count() == 1)
        && fields
            .iter()
            .filter(|field| field.starts_with("mi_"))
            .count()
            == 1
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|interface| {
            management(interface)
                && interfaces
                    .iter()
                    .filter(|other| {
                        management(other)
                            && channel::collection_group(interface)
                                == channel::collection_group(other)
                    })
                    .count()
                    == 1
        })
        .collect()
}

fn report_proof(api: &HidApi, interface: &HidInterface) -> FeatureReportProof {
    if !management(interface) {
        return FeatureReportProof::Unknown;
    }
    let Some(descriptor) = descriptor::Descriptor::open(api, interface) else {
        return FeatureReportProof::Unknown;
    };
    descriptor.single_feature_report(interface, REPORT_BYTES, &[0])
}

type CacheKey = (String, String);

fn cache_key(interface: &HidInterface) -> CacheKey {
    (
        interface.path.to_ascii_lowercase(),
        interface.serial.clone(),
    )
}

#[derive(Debug, PartialEq, Eq)]
enum ReadError {
    Unavailable,
    OtherMouse,
}

#[derive(Default)]
struct Schedule {
    next: Option<Instant>,
    sample: Option<Snapshot>,
}

impl Schedule {
    fn poll(
        &mut self,
        started: Instant,
        query: impl FnOnce() -> Result<Snapshot, ReadError>,
    ) -> Result<Snapshot, String> {
        // The GUI schedules from the start of a round, not the end of HID I/O.
        // Reuse the original timestamp between rounds, never a new measurement.
        if self.next.is_some_and(|next| started < next) {
            return self.sample.clone().ok_or_else(|| UNAVAILABLE.into());
        }
        let result = query();
        self.next = match &result {
            Ok(_) => Some(started + SUCCESS_INTERVAL),
            Err(ReadError::OtherMouse) => Some(started + OTHER_MOUSE_BACKOFF),
            // Sleeping, busy and silent receivers must accept the next refresh.
            Err(ReadError::Unavailable) => None,
        };
        self.sample = result.as_ref().ok().cloned();
        result.map_err(|_| UNAVAILABLE.into())
    }
}

type Schedules = BTreeMap<CacheKey, Arc<Mutex<Schedule>>>;

fn schedules() -> &'static Mutex<Schedules> {
    static SCHEDULES: OnceLock<Mutex<Schedules>> = OnceLock::new();
    SCHEDULES.get_or_init(Default::default)
}

fn target(interface: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::NdiyN1, interface, 0);
    target.family = DeviceFamily::Mouse;
    target
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ReceiverStatus {
    online: bool,
    can_read: bool,
    can_send: bool,
    battery: u8,
}

/// QMK's bridge removes the Feature report ID and decodes these offsets from
/// its 64-byte payload. X-Battery receives the 65-byte Windows buffer.
fn status(frame: &[u8]) -> Option<ReceiverStatus> {
    if frame.len() != usize::from(REPORT_BYTES) || frame[0] != 0 {
        return None;
    }
    let payload = &frame[1..];
    if !matches!(payload[6], 2 | 3)
        || payload[0] > 1
        || payload[2] > 100
        || payload[3] > 1
        || payload[4] > 1
        || payload[5] > 1
        || payload[8] != 0
    {
        return None;
    }
    Some(ReceiverStatus {
        online: payload[4] == 0,
        can_read: payload[0] == 1,
        can_send: payload[5] == 1,
        battery: payload[2],
    })
}

fn mouse_id(frame: &[u8]) -> Option<u32> {
    if frame.len() != usize::from(REPORT_BYTES) || frame[0] != 0 {
        return None;
    }
    let payload = &frame[1..];
    if payload[0] != 0x8f {
        return None;
    }
    let id = u32::from_le_bytes(payload[1..5].try_into().ok()?);
    (!matches!(id, 0 | u32::MAX)).then_some(id)
}

fn identify_request() -> [u8; 10] {
    // Windows buffer starts with Feature report ID 0. QMK's Bit7 checksum is
    // at payload byte 7: 0xFF - sum(payload[0..=6]) modulo 256.
    [0, 0x8f, 0, 0, 0, 0, 0, 0, 0x70, 0]
}

trait Channel {
    fn send(&mut self, packet: &[u8]) -> bool;
    fn receive(&mut self) -> Option<Vec<u8>>;
    fn pause(&mut self, millis: u64);
}

struct NativeChannel(FeatureChannel);

impl Channel for NativeChannel {
    fn send(&mut self, packet: &[u8]) -> bool {
        self.0.send(packet, IO_TIMEOUT_MS).is_ok()
    }

    fn receive(&mut self) -> Option<Vec<u8>> {
        self.0.receive(0, IO_TIMEOUT_MS).ok()
    }

    fn pause(&mut self, millis: u64) {
        std::thread::sleep(std::time::Duration::from_millis(millis));
    }
}

fn query_status(channel: &mut impl Channel) -> Option<Vec<u8>> {
    channel.pause(10);
    if !channel.send(&[0, 0xf7]) {
        return None;
    }
    channel.pause(10);
    channel.receive()
}

fn online_status(
    interface: &HidInterface,
    channel: &mut impl Channel,
    operation: &'static str,
) -> Result<ReceiverStatus, ReadError> {
    let started = Instant::now();
    let reply = query_status(channel);
    let state = reply.as_deref().and_then(status);
    let outcome = match state {
        Some(s) if !s.online => trace::Outcome::Offline,
        Some(_) => trace::Outcome::Ok,
        None if reply.is_some() => trace::Outcome::InvalidData,
        None => trace::Outcome::NoReply,
    };
    trace::record(
        interface,
        BackendId::NdiyN1,
        operation,
        0,
        0xf7,
        REPORT_BYTES.into(),
        reply.as_ref().map_or(0, Vec::len),
        started,
        outcome,
    );
    state.filter(|s| s.online).ok_or(ReadError::Unavailable)
}

fn wait_ready(
    interface: &HidInterface,
    channel: &mut impl Channel,
    ready: impl Fn(ReceiverStatus) -> bool,
) -> Result<(), ReadError> {
    for attempt in 0..5 {
        if attempt > 0 {
            channel.pause(100);
        }
        if ready(online_status(interface, channel, "query-status")?) {
            return Ok(());
        }
    }
    Err(ReadError::Unavailable)
}

fn read_with(interface: &HidInterface, channel: &mut impl Channel) -> Result<Snapshot, ReadError> {
    // F6 selects the mouse route; 8F asks only for its ID. Don't consume the
    // queued reply with FC until the receiver reports that it is readable.
    wait_ready(interface, channel, |s| s.can_send)?;
    channel.pause(10);
    if !channel.send(&[0, 0xf6, 5]) {
        return Err(ReadError::Unavailable);
    }
    channel.pause(20);
    let started = Instant::now();
    if !channel.send(&identify_request()) {
        return Err(ReadError::Unavailable);
    }
    channel.pause(110);
    wait_ready(interface, channel, |s| s.can_read)?;
    channel.pause(10);
    if !channel.send(&[0, 0xfc]) {
        return Err(ReadError::Unavailable);
    }
    channel.pause(10);
    let identity = channel.receive();
    let id = identity.as_deref().and_then(mouse_id);
    let outcome = match id {
        Some(id) if N1_VARIANTS.contains(&id) => trace::Outcome::Ok,
        _ if identity.is_some() => trace::Outcome::InvalidData,
        _ => trace::Outcome::NoReply,
    };
    trace::record(
        interface,
        BackendId::NdiyN1,
        "identify-mouse",
        0,
        0x8f,
        REPORT_BYTES.into(),
        identity.as_ref().map_or(0, Vec::len),
        started,
        outcome,
    );
    if !N1_VARIANTS.contains(&id.ok_or(ReadError::Unavailable)?) {
        return Err(ReadError::OtherMouse);
    }

    let current = online_status(interface, channel, "query-battery")?;
    let mut target = target(interface);
    target.name = BackendId::NdiyN1.name().into();
    target.verified_identity = true;
    Ok(Snapshot {
        target,
        battery: Some(Battery {
            percent: Some(current.battery),
            estimated_percent: None,
            charging: None,
            voltage_mv: None,
            approximate: false,
            level: None,
        }),
        battery_at: Some(Instant::now()),
        battery_unavailable: false,
        connected: true,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

impl DeviceBackend for NdiyN1 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        let eligible: Vec<_> = candidates(interfaces)
            .into_iter()
            .filter(|interface| report_proof(api, interface) == FeatureReportProof::Match(0))
            .collect();
        // Unplugging the only receiver must forget its sample and any backoff,
        // even though there is no worker left to call read().
        schedules()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|key, _| eligible.iter().any(|i| cache_key(i) == *key));
        Ok(eligible.into_iter().map(target).collect())
    }

    fn read(&self, api: &HidApi, t: &Target, _: bool) -> Result<Snapshot, String> {
        let interface = t.hid()?;
        if t.backend != BackendId::NdiyN1
            || t.address != 0
            || !management(interface)
            || t.key != target(interface).key
        {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&channel::collection_group(interface));
        let _guard = lock.lock().unwrap_or_else(|error| error.into_inner());
        let schedule = schedules()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(cache_key(interface))
            .or_default()
            .clone();
        let mut schedule = schedule.lock().unwrap_or_else(|e| e.into_inner());
        schedule.poll(Instant::now(), || {
            let interfaces = enumeration::scan(api)
                .map_err(|_| ReadError::Unavailable)?
                .interfaces;
            let current = candidates(&interfaces)
                .into_iter()
                .find(|candidate| {
                    candidate.path.eq_ignore_ascii_case(&interface.path)
                        && candidate.serial == interface.serial
                        && report_proof(api, candidate) == FeatureReportProof::Match(0)
                })
                .ok_or(ReadError::Unavailable)?;
            let feature = FeatureChannel::open(current).map_err(|_| ReadError::Unavailable)?;
            read_with(current, &mut NativeChannel(feature))
        })
    }
}
