use super::*;
use std::{collections::BTreeMap, time::Duration};

const REPORT_ID: u8 = 0x21;
const REPORT_LENGTH: u16 = 31;

pub(super) fn control_group(interface: &HidInterface) -> Option<String> {
    if interface.vendor_id != 0x03f0
        || interface.product_id != 0x098d
        || interface.usage_page != 0xff43
        || interface.usage != 0x0202
    {
        return None;
    }
    let path = interface.path.to_ascii_lowercase();
    let parts: Vec<_> = path.split('#').collect();
    if parts.len() != 4 || parts[0] != r"\\?\hid" || parts[3].is_empty() || path.contains('\0') {
        return None;
    }
    let fields: Vec<_> = parts[1].split('&').collect();
    for (prefix, expected) in [("vid_", "vid_03f0"), ("pid_", "pid_098d"), ("mi_", "mi_03")] {
        let actual: Vec<_> = fields
            .iter()
            .copied()
            .filter(|field| field.starts_with(prefix))
            .collect();
        if actual != [expected] {
            return None;
        }
    }
    let collections: Vec<_> = fields
        .iter()
        .filter_map(|field| field.strip_prefix("col"))
        .collect();
    let [collection] = collections.as_slice() else {
        return None;
    };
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
    let hardware = fields
        .into_iter()
        .filter(|field| !field.starts_with("col"))
        .collect::<Vec<_>>()
        .join("&");
    Some(format!("{}#{hardware}#{instance}#{}", parts[0], parts[3]))
}

fn control(interface: &HidInterface) -> bool {
    control_group(interface).is_some()
        && interface.path.split('#').nth(1).is_some_and(|hardware| {
            hardware
                .split('&')
                .any(|field| field.eq_ignore_ascii_case("col01"))
        })
        && interface.input_len == REPORT_LENGTH
        && interface.output_len == REPORT_LENGTH
        && interface.feature_len == 0
}

fn report_ids(api: &HidApi, interface: &HidInterface) -> Option<(u8, u8)> {
    descriptor::Descriptor::open(api, interface)?.single_input_output_byte_report_ids(
        interface,
        REPORT_LENGTH,
        REPORT_LENGTH,
    )
}

fn proven_with(
    interface: &HidInterface,
    proof: impl FnOnce(&HidInterface) -> Option<(u8, u8)>,
) -> bool {
    control(interface) && proof(interface) == Some((REPORT_ID, REPORT_ID))
}

fn discover_with(
    interfaces: &[HidInterface],
    mut proof: impl FnMut(&HidInterface) -> Option<(u8, u8)>,
) -> Vec<Target> {
    let candidates: Vec<_> = interfaces
        .iter()
        .filter_map(|interface| control_group(interface).map(|group| (interface, group)))
        .collect();
    let mut counts = BTreeMap::new();
    for (_, group) in &candidates {
        *counts.entry(group.clone()).or_insert(0usize) += 1;
    }
    candidates
        .into_iter()
        .filter(|(interface, group)| counts[group] == 1 && proven_with(interface, &mut proof))
        .map(|(interface, _)| {
            let mut target = Target::new(BackendId::HyperX, interface, 0);
            target.name = "HyperX Cloud Alpha Wireless".into();
            target.family = DeviceFamily::Headset;
            target
        })
        .collect()
}

pub(super) fn discover(api: &HidApi, interfaces: &[HidInterface]) -> Vec<Target> {
    discover_with(interfaces, |interface| report_ids(api, interface))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Query {
    Connection,
    Battery,
    Charging,
}

impl Query {
    fn command(self) -> u8 {
        match self {
            Self::Connection => 0x03,
            Self::Battery => 0x0b,
            Self::Charging => 0x0c,
        }
    }

    fn packet(self) -> [u8; REPORT_LENGTH as usize] {
        let mut packet = [0; REPORT_LENGTH as usize];
        packet[..3].copy_from_slice(&[REPORT_ID, 0xbb, self.command()]);
        packet
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Reply {
    Connection(bool),
    Battery(Option<u8>),
    Charging(Option<bool>),
}

fn reply(frame: &[u8], query: Query) -> Option<Reply> {
    if frame.len() != usize::from(REPORT_LENGTH)
        || !frame.starts_with(&[REPORT_ID, 0xbb, query.command()])
        || frame == query.packet().as_slice()
    {
        return None;
    }
    match query {
        Query::Connection => match frame[3] {
            1 => Some(Reply::Connection(false)),
            2 => Some(Reply::Connection(true)),
            _ => None,
        },
        Query::Battery => Some(Reply::Battery(
            (1..=100).contains(&frame[3]).then_some(frame[3]),
        )),
        Query::Charging => Some(Reply::Charging(match frame[3] {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        })),
    }
}

fn query(
    device: &mut HidDevice,
    interface: &HidInterface,
    command: Query,
    deadline: Instant,
) -> Option<Reply> {
    let started = Instant::now();
    let remaining = deadline.checked_duration_since(started)?;
    let timeout = remaining.as_millis().min(2000) as u32;
    if timeout == 0 {
        return None;
    }
    let response =
        device.transact_with_input_report(&command.packet(), REPORT_ID, timeout, |frame| {
            reply(frame, command).is_some()
        });
    let parsed = response.as_deref().and_then(|frame| reply(frame, command));
    trace::record(
        interface,
        BackendId::HyperX,
        match command {
            Query::Connection => "alpha-wireless-connection",
            Query::Battery => "alpha-wireless-battery",
            Query::Charging => "alpha-wireless-charging",
        },
        0x21bb,
        command.command(),
        usize::from(REPORT_LENGTH),
        response.as_ref().map_or(0, Vec::len),
        started,
        match parsed {
            Some(Reply::Connection(false)) => trace::Outcome::Offline,
            Some(Reply::Battery(None) | Reply::Charging(None)) => trace::Outcome::InvalidData,
            Some(_) => trace::Outcome::Ok,
            None => trace::Outcome::NoReply,
        },
    );
    parsed
}

fn sample(mut query: impl FnMut(Query) -> Option<Reply>) -> Option<Sample> {
    let connected = match query(Query::Connection) {
        Some(Reply::Connection(connected)) => connected,
        _ => return None,
    };
    let mut result = Sample {
        connected,
        battery: None,
        measured: None,
    };
    if !connected {
        return Some(result);
    }
    let percent = match query(Query::Battery) {
        Some(Reply::Battery(Some(percent))) => Some((percent, Instant::now())),
        _ => None,
    };
    let charging = match query(Query::Charging) {
        Some(Reply::Charging(Some(charging))) => Some((charging, Instant::now())),
        _ => None,
    };
    let measured = percent.map(|(_, measured)| measured).or_else(|| {
        charging
            .filter(|(charging, _)| *charging)
            .map(|(_, measured)| measured)
    });
    if measured.is_none() {
        return Some(result);
    }
    match query(Query::Connection) {
        Some(Reply::Connection(true)) => {
            result.battery = Some(Battery {
                percent: percent.map(|(percent, _)| percent),
                estimated_percent: None,
                charging: charging.map(|(charging, _)| charging),
                voltage_mv: None,
                approximate: false,
                level: None,
            });
            result.measured = measured;
        }
        Some(Reply::Connection(false)) => result.connected = false,
        _ => (),
    }
    Some(result)
}

fn read_with(
    target: &Target,
    query: impl FnMut(Query) -> Option<Reply>,
) -> Result<Snapshot, String> {
    sample(query)
        .map(|sample| snapshot(target, sample))
        .ok_or_else(|| crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into())
}

pub(super) fn read(api: &HidApi, target: &Target) -> Result<Snapshot, String> {
    let interface = target.hid()?;
    if !proven_with(interface, |interface| report_ids(api, interface)) {
        return Err(crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into());
    }
    let lock = channel::lock(&interface.path);
    let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut device = HidDevice::open(interface)?;
    let deadline = Instant::now() + Duration::from_secs(3);
    read_with(target, |command| {
        query(&mut device, interface, command, deadline)
    })
}
