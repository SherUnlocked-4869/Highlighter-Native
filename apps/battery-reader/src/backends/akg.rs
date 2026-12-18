//! AKG N9 Hybrid, based on VigilWatt c97adc389b60b0e945a62cddacbaaace39887723.
//! Protocol/fixture provenance and MIT attribution: THIRD_PARTY_NOTICES.md.
use super::*;
use crate::win32::*;
use std::time::{Duration, Instant};

pub struct Akg;

const LENGTH: u16 = 62;
const INPUT_ID: u8 = 7;
const OUTPUT_ID: u8 = 6;
const MAX_FRAGMENT: usize = 59;
const MAX_MESSAGE: usize = 1024;
const IO_TIMEOUT_MS: u32 = 500;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(interface: &HidInterface) -> bool {
    interface.vendor_id == 0x0ecb
        && interface.product_id == 0x20d9
        && interface.usage_page == 0xff13
        && interface.usage == 1
}

fn receiver_group(interface: &HidInterface) -> Option<String> {
    if !management(interface) {
        return None;
    }
    let path = interface.path.to_ascii_lowercase();
    let parts: Vec<_> = path.split('#').collect();
    if parts.len() != 4
        || parts[0] != r"\\?\hid"
        || parts[3].is_empty()
        || path.contains('\0')
        || parts[1..].iter().any(|part| part.contains(['\\', '/']))
    {
        return None;
    }
    let fields: Vec<_> = parts[1].split('&').collect();
    if fields.len() != 4 || fields[..3] != ["vid_0ecb", "pid_20d9", "mi_03"] {
        return None;
    }
    let collection = fields[3].strip_prefix("col")?;
    if collection.len() != 2 || !collection.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let (instance, index) = parts[2].rsplit_once('&')?;
    if instance.split('&').count() < 2
        || instance.split('&').any(str::is_empty)
        || index.len() != 4
        || !index.starts_with("00")
        || !index.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    Some(format!(
        "{}#vid_0ecb&pid_20d9&mi_03#{instance}#{}",
        parts[0], parts[3]
    ))
}

fn control(interface: &HidInterface) -> bool {
    receiver_group(interface).is_some()
        && interface
            .path
            .to_ascii_lowercase()
            .contains("&mi_03&col02#")
        && interface.input_len == LENGTH
        && interface.output_len == LENGTH
        && interface.feature_len == 0
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|interface| {
            control(interface)
                && interfaces
                    .iter()
                    .filter(|other| receiver_group(other) == receiver_group(interface))
                    .count()
                    == 1
        })
        .collect()
}

fn descriptor_gate(interface: &HidInterface, proof: impl FnOnce() -> Option<(u8, u8)>) -> bool {
    control(interface) && proof() == Some((INPUT_ID, OUTPUT_ID))
}

fn proven(api: &HidApi, interface: &HidInterface) -> bool {
    descriptor_gate(interface, || {
        descriptor::Descriptor::open(api, interface)?
            .single_input_output_report_ids(interface, LENGTH, LENGTH)
    })
}

fn target(interface: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::Akg, interface, 0);
    target.name = "AKG N9 Hybrid".into();
    target.family = DeviceFamily::Headset;
    target
}

fn valid_target(candidate: &Target) -> bool {
    candidate.backend == BackendId::Akg
        && candidate.address == 0
        && candidate
            .hid()
            .is_ok_and(|interface| control(interface) && candidate.key == target(interface).key)
}

fn current_interface<'a>(
    original: &Target,
    interfaces: &'a [HidInterface],
) -> Option<&'a HidInterface> {
    if !valid_target(original) {
        return None;
    }
    let path = &original.hid().ok()?.path;
    candidates(interfaces)
        .into_iter()
        .find(|interface| interface.path.eq_ignore_ascii_case(path))
}

fn request() -> [u8; LENGTH as usize] {
    let mut packet = [0; LENGTH as usize];
    packet[..10].copy_from_slice(&[OUTPUT_ID, 7, 0x80, 5, 0x5a, 3, 0, 0xd6, 0x0c, 0]);
    packet
}

fn payload(report: &[u8]) -> Result<Option<&[u8]>, ()> {
    if report.first().is_some_and(|id| *id != INPUT_ID) {
        return Ok(None);
    }
    if report.len() != usize::from(LENGTH)
        || report[2] != 0x80
        || usize::from(report[1]) > MAX_FRAGMENT
    {
        return Err(());
    }
    Ok(Some(&report[3..3 + usize::from(report[1])]))
}

#[derive(Default)]
struct Assembler {
    pending: Vec<u8>,
}

impl Assembler {
    fn accept(&mut self, fragment: &[u8]) -> Result<Vec<Vec<u8>>, ()> {
        if fragment.len() > MAX_FRAGMENT
            || self.pending.len() + fragment.len() > MAX_MESSAGE + MAX_FRAGMENT
        {
            return Err(());
        }
        self.pending.extend_from_slice(fragment);
        let mut consumed = 0;
        let mut messages = Vec::new();
        while consumed < self.pending.len() {
            let remaining = &self.pending[consumed..];
            if remaining[0] != 5 {
                return Err(());
            }
            if remaining.len() < 4 {
                break;
            }
            if !matches!(remaining[1], 0x5b..=0x5d) {
                return Err(());
            }
            let length = 4 + usize::from(u16::from_le_bytes([remaining[2], remaining[3]]));
            if !(6..=MAX_MESSAGE).contains(&length) {
                return Err(());
            }
            if remaining.len() < length {
                break;
            }
            messages.push(remaining[..length].to_vec());
            consumed += length;
        }
        self.pending.drain(..consumed);
        Ok(messages)
    }
}

fn battery_message(message: &[u8]) -> bool {
    message.len() >= 6
        && message[0] == 5
        && matches!(message[1], 0x5b..=0x5d)
        && message.len() == 4 + usize::from(u16::from_le_bytes([message[2], message[3]]))
        && message[4..6] == [0xd6, 0x0c]
}

fn percent(message: &[u8]) -> Option<u8> {
    (battery_message(message)
        && message.len() == 9
        && message[1] == 0x5d
        && message[6..8] == [0, 0]
        && message[8] <= 100)
        .then(|| message[8])
}

trait Transport {
    fn read(&mut self, timeout_ms: u32) -> Option<Vec<u8>>;
    fn write(&mut self, packet: &[u8], timeout_ms: u32) -> bool;
}

fn remaining_timeout(deadline: Duration, now: Duration) -> Option<u32> {
    let remaining = deadline.checked_sub(now)?.as_millis();
    (remaining > 0).then(|| remaining.min(u128::from(IO_TIMEOUT_MS)) as u32)
}

fn query_with(
    transport: &mut impl Transport,
    mut now: impl FnMut() -> Duration,
    mut delay: impl FnMut(Duration),
) -> Option<u8> {
    let idle_deadline = now() + Duration::from_secs(1);
    let mut idle = false;
    for attempt in 0..20 {
        let report = transport.read(remaining_timeout(idle_deadline, now())?);
        remaining_timeout(idle_deadline, now())?;
        if let Some(report) = report {
            if payload(&report).ok()?.is_some_and(<[u8]>::is_empty) {
                idle = true;
                break;
            }
        }
        if attempt < 19 {
            delay(Duration::from_millis(u64::from(
                remaining_timeout(idle_deadline, now())?.min(50),
            )));
        }
    }
    if !idle || !transport.write(&request(), IO_TIMEOUT_MS) {
        return None;
    }
    let response_deadline = now() + Duration::from_secs(3);
    let mut assembler = Assembler::default();
    let mut previous: Option<Vec<u8>> = None;
    let mut acknowledged = false;
    for _ in 0..60 {
        delay(Duration::from_millis(u64::from(
            remaining_timeout(response_deadline, now())?.min(50),
        )));
        let report = transport.read(remaining_timeout(response_deadline, now())?);
        remaining_timeout(response_deadline, now())?;
        let Some(report) = report else {
            continue;
        };
        let Some(fragment) = payload(&report).ok()? else {
            continue;
        };
        if fragment.is_empty() {
            previous = None;
            continue;
        }
        if previous.as_deref() == Some(fragment) {
            continue;
        }
        previous = Some(fragment.to_vec());
        for message in assembler.accept(fragment).ok()? {
            if !battery_message(&message) {
                continue;
            }
            if message[1] == 0x5b {
                if message.len() != 7 || message[6] != 0 {
                    return None;
                }
                acknowledged = true;
            } else if message[1] == 0x5d && acknowledged {
                return percent(&message);
            }
        }
    }
    None
}

struct ControlChannel {
    interface: HidInterface,
    handle: Handle,
    event: Handle,
    request_bytes: usize,
    reply_bytes: usize,
}

impl ControlChannel {
    fn open(interface: &HidInterface) -> Result<Self, String> {
        if !control(interface) {
            return Err(UNAVAILABLE.into());
        }
        let handle = unsafe {
            CreateFileW(
                to_wide(&interface.path).as_ptr(),
                GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                core::ptr::null_mut(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                core::ptr::null_mut(),
            )
        };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err(UNAVAILABLE.into());
        }
        let event = unsafe { CreateEventW(core::ptr::null_mut(), 0, 0, core::ptr::null()) };
        if event.is_null() || event == INVALID_HANDLE_VALUE {
            unsafe {
                CloseHandle(handle);
            }
            return Err(UNAVAILABLE.into());
        }
        Ok(Self {
            interface: interface.clone(),
            handle,
            event,
            request_bytes: 0,
            reply_bytes: 0,
        })
    }

    fn finish(
        &mut self,
        ok: i32,
        mut transferred: u32,
        overlapped: &mut Overlapped,
        timeout_ms: u32,
    ) -> Option<usize> {
        if ok == 0 {
            if last_error() != ERROR_IO_PENDING {
                return None;
            }
            if unsafe { WaitForSingleObject(self.event, timeout_ms) } != WAIT_OBJECT_0 {
                unsafe {
                    CancelIoEx(self.handle, overlapped);
                    GetOverlappedResult(self.handle, overlapped, &mut transferred, 1);
                }
                return None;
            }
            if unsafe { GetOverlappedResult(self.handle, overlapped, &mut transferred, 0) } == 0 {
                return None;
            }
        }
        Some(transferred as usize)
    }
}

impl Transport for ControlChannel {
    fn read(&mut self, timeout_ms: u32) -> Option<Vec<u8>> {
        let report = crate::hid::query_report_with_handles(
            self.handle,
            self.event,
            usize::from(LENGTH),
            INPUT_ID,
            false,
            timeout_ms,
        );
        let bytes = report.as_deref().unwrap_or_default();
        self.reply_bytes += bytes.len();
        crate::capture::record(&self.interface.path, "get-input", bytes, report.is_some());
        report
    }

    fn write(&mut self, packet: &[u8], timeout_ms: u32) -> bool {
        if packet != request() {
            return false;
        }
        self.request_bytes += packet.len();
        let mut overlapped = Overlapped {
            h_event: self.event,
            ..Default::default()
        };
        let mut transferred = 0;
        let ok = unsafe {
            WriteFile(
                self.handle,
                packet.as_ptr().cast(),
                packet.len() as u32,
                &mut transferred,
                &mut overlapped,
            )
        };
        let success =
            self.finish(ok, transferred, &mut overlapped, timeout_ms) == Some(packet.len());
        crate::capture::record(&self.interface.path, "write", packet, success);
        success
    }
}

impl Drop for ControlChannel {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.event);
            CloseHandle(self.handle);
        }
    }
}

fn read_with(original: &Target, query: impl FnOnce() -> Option<u8>) -> Result<Snapshot, String> {
    if !valid_target(original) {
        return Err(UNAVAILABLE.into());
    }
    let percent = query().filter(|value| *value <= 100).ok_or(UNAVAILABLE)?;
    let mut target = target(original.hid()?);
    target.verified_identity = true;
    Ok(Snapshot {
        target,
        battery: Some(Battery {
            percent: Some(percent),
            charging: None,
            estimated_percent: None,
            voltage_mv: None,
            approximate: false,
            level: None,
        }),
        battery_at: Some(Instant::now()),
        connected: true,
        battery_unavailable: false,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

impl DeviceBackend for Akg {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|interface| proven(api, interface))
            .map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, original: &Target, _: bool) -> Result<Snapshot, String> {
        if !valid_target(original) {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&receiver_group(original.hid()?).ok_or(UNAVAILABLE)?);
        let _guard = match lock.try_lock() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return Err(UNAVAILABLE.into()),
        };
        let interfaces = enumeration::scan(api)?.interfaces;
        let interface = current_interface(original, &interfaces)
            .filter(|interface| proven(api, interface))
            .ok_or(UNAVAILABLE)?;
        let mut transport = ControlChannel::open(interface)?;
        read_with(&target(interface), || {
            let started = Instant::now();
            let result = query_with(&mut transport, || started.elapsed(), std::thread::sleep);
            trace::record(
                interface,
                BackendId::Akg,
                "query-battery",
                0x0cd6,
                OUTPUT_ID,
                transport.request_bytes,
                transport.reply_bytes,
                started,
                if result.is_some() {
                    trace::Outcome::Ok
                } else {
                    trace::Outcome::NoReply
                },
            );
            result
        })
    }
}
