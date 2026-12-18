//! K87S GLW receiver: read the selected profile, without configuration repair.
//! Its exact M HUB catalog entry selects this channel and config-byte layout.
use super::*;
use crate::hid::HidDevice;
use std::time::{Duration, Instant};

pub struct MchoseK87s;

const PRODUCT: &str = "MCHOSE K87S 2.4G";
const REPORT_BYTES: u16 = 65;
const PAYLOAD_BYTES: usize = 64;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x3837 && i.product_id == 0x3033 && i.usage_page == 1 && i.usage == 0
}

fn receiver_group(i: &HidInterface) -> Option<String> {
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
    {
        return None;
    }
    let fields: Vec<_> = parts[1].split('&').collect();
    for (prefix, expected) in [("vid_", i.vendor_id), ("pid_", i.product_id)] {
        let values: Vec<_> = fields
            .iter()
            .filter_map(|field| field.strip_prefix(prefix))
            .collect();
        let [value] = values.as_slice() else {
            return None;
        };
        if value.len() != 4 || u16::from_str_radix(value, 16).ok() != Some(expected) {
            return None;
        }
    }
    let interfaces: Vec<_> = fields
        .iter()
        .filter_map(|field| field.strip_prefix("mi_"))
        .collect();
    let [interface] = interfaces.as_slice() else {
        return None;
    };
    if interface.len() != 2 || !interface.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let collections: Vec<_> = fields
        .iter()
        .filter_map(|field| field.strip_prefix("col"))
        .collect();
    if collections.is_empty() {
        return Some(path);
    }
    let [collection] = collections.as_slice() else {
        return None;
    };
    if collection.len() != 2 || !collection.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let (instance, index) = parts[2].rsplit_once('&')?;
    if instance.split('&').count() < 2
        || index.len() != 4
        || !index.starts_with("00")
        || !index.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    let hardware = fields
        .into_iter()
        .filter(|field| !field.starts_with("col"))
        .collect::<Vec<_>>()
        .join("&");
    Some(format!("{}#{hardware}#{instance}#{}", parts[0], parts[3]))
}

fn control(i: &HidInterface) -> bool {
    management(i)
        && i.product == PRODUCT
        && i.input_len == REPORT_BYTES
        && i.output_len == REPORT_BYTES
        && receiver_group(i).is_some()
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|i| {
            control(i)
                && interfaces
                    .iter()
                    .filter(|other| management(other) && receiver_group(i) == receiver_group(other))
                    .count()
                    == 1
        })
        .collect()
}

fn input_id(api: &HidApi, i: &HidInterface) -> Option<u8> {
    if !control(i) {
        return None;
    }
    let (input, output) = descriptor::Descriptor::open(api, i)?.single_input_output_report_ids(
        i,
        REPORT_BYTES,
        REPORT_BYTES,
    )?;
    (output == 0).then_some(input)
}

fn target(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::MchoseK87s, i, 0);
    t.name = "MCHOSE K87S".into();
    t.family = DeviceFamily::Keyboard;
    t
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Base,
    ProfileHead(u8),
    ProfileTail(u8),
}

impl Page {
    fn fields(self) -> Option<(u8, u16, u8)> {
        match self {
            Self::Base => Some((4, 0, 56)),
            Self::ProfileHead(slot) if slot < 4 => Some((5, u16::from(slot) * 64, 56)),
            Self::ProfileTail(slot) if slot < 4 => Some((5, u16::from(slot) * 64 + 56, 8)),
            _ => None,
        }
    }

    fn request(self) -> Option<[u8; REPORT_BYTES as usize]> {
        let (command, offset, length) = self.fields()?;
        let mut frame = [0; REPORT_BYTES as usize];
        frame[1] = 0x55;
        frame[2] = command;
        frame[5] = length;
        frame[6..8].copy_from_slice(&offset.to_le_bytes());
        frame[4] = frame[5..]
            .iter()
            .fold(0u8, |sum, byte| sum.wrapping_add(*byte));
        Some(frame)
    }
}

fn payload(frame: &[u8], input_id: u8) -> Option<&[u8]> {
    if input_id == 0 {
        (frame.len() == PAYLOAD_BYTES).then_some(frame)
    } else if frame.len() == usize::from(REPORT_BYTES) && frame.first() == Some(&input_id) {
        Some(&frame[1..])
    } else {
        None
    }
}

fn response(frame: &[u8], input_id: u8, page: Page) -> Option<&[u8]> {
    let data = payload(frame, input_id)?;
    let (command, offset, length) = page.fields()?;
    if data[..2] != [0xaa, command] || data[4] != length || data[5..7] != offset.to_le_bytes() {
        return None;
    }
    // The SDK does not establish a reply checksum or the semantics of the
    // other header bytes. Require the entire requested range instead.
    Some(&data[8..8 + usize::from(length)])
}

fn active_profile(base: &[u8]) -> Option<u8> {
    if base.len() != 56 || base[0] >= 4 || base[1] > 4 {
        return None;
    }
    let index = base[0];
    let mut sorted = [0; 4];
    sorted.copy_from_slice(&base[2..6]);
    sorted.sort_unstable();
    if sorted == [0, 1, 2, 3] {
        (base[1] > 0 && index < base[1]).then_some(base[2 + usize::from(index)])
    } else if base[2..6] == [0, 0, 0, 0] {
        // Legacy firmware has no order table. Only its absent (zero) table is
        // accepted; a malformed partial permutation is not silently repaired.
        (base[1] == 0 || index < base[1]).then_some(index)
    } else {
        None
    }
}

fn battery(config: &[u8]) -> Option<Battery> {
    if config.len() != 64 {
        return None;
    }
    let raw = config[32] & 0x7f;
    if !(1..=100).contains(&raw) {
        return None;
    }
    // K87S does not advertise M HUB's 1% precision capability. Match the
    // official ten-percent display bands rather than claim exact precision.
    let estimated = (((u16::from(raw) + 5) / 10).max(1) * 10).min(100) as u8;
    Some(Battery {
        percent: None,
        estimated_percent: Some(estimated),
        charging: None,
        voltage_mv: None,
        approximate: true,
        level: None,
    })
}

fn read_with(
    t: &Target,
    input_id: u8,
    mut exchange: impl FnMut(Page, &[u8]) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let i = t.hid()?;
    if t.backend != BackendId::MchoseK87s || !control(i) {
        return Err(UNAVAILABLE.into());
    }
    let first = exchange(Page::Base, &Page::Base.request().unwrap()).ok_or(UNAVAILABLE)?;
    let base = response(&first, input_id, Page::Base).ok_or(UNAVAILABLE)?;
    let slot = active_profile(base).ok_or(UNAVAILABLE)?;
    let head = Page::ProfileHead(slot);
    let tail = Page::ProfileTail(slot);
    let first_config = exchange(head, &head.request().unwrap()).ok_or(UNAVAILABLE)?;
    let mut config = response(&first_config, input_id, head)
        .ok_or(UNAVAILABLE)?
        .to_vec();
    let measured = Instant::now();
    let last_config = exchange(tail, &tail.request().unwrap()).ok_or(UNAVAILABLE)?;
    config.extend_from_slice(response(&last_config, input_id, tail).ok_or(UNAVAILABLE)?);
    let battery = battery(&config).ok_or(UNAVAILABLE)?;
    let last = exchange(Page::Base, &Page::Base.request().unwrap()).ok_or(UNAVAILABLE)?;
    let final_base = response(&last, input_id, Page::Base).ok_or(UNAVAILABLE)?;
    if active_profile(final_base) != Some(slot) || final_base[..6] != base[..6] {
        return Err(UNAVAILABLE.into());
    }
    let mut target = target(i);
    target.verified_identity = true;
    Ok(Snapshot {
        target,
        battery: Some(battery),
        battery_at: Some(measured),
        battery_unavailable: false,
        connected: true,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

impl DeviceBackend for MchoseK87s {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|i| input_id(api, i).is_some())
            .map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, t: &Target, _: bool) -> Result<Snapshot, String> {
        if t.backend != BackendId::MchoseK87s {
            return Err(UNAVAILABLE.into());
        }
        let i = t.hid()?;
        let input_id = input_id(api, i).ok_or(UNAVAILABLE)?;
        let lock = channel::lock(&receiver_group(i).ok_or(UNAVAILABLE)?);
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut device = HidDevice::open(i)?;
        let deadline = Instant::now() + Duration::from_secs(3);
        read_with(t, input_id, |page, packet| {
            let remaining = deadline.checked_duration_since(Instant::now())?;
            let timeout = remaining.as_millis().min(1_000) as u32;
            if timeout == 0 {
                return None;
            }
            let started = Instant::now();
            let (command, offset, _) = page.fields()?;
            let mut frames = 32;
            let result = device.transact_with_input_report(packet, input_id, timeout, |frame| {
                frames -= 1;
                response(frame, input_id, page).is_some() || frames == 0
            });
            trace::record(
                i,
                BackendId::MchoseK87s,
                if page == Page::Base {
                    "query-base"
                } else {
                    "query-profile"
                },
                offset,
                command,
                packet.len(),
                result.as_ref().map_or(0, Vec::len),
                started,
                match result.as_deref() {
                    Some(frame) if response(frame, input_id, page).is_some() => trace::Outcome::Ok,
                    Some(_) => trace::Outcome::InvalidData,
                    None => trace::Outcome::NoReply,
                },
            );
            result
        })
    }
}
