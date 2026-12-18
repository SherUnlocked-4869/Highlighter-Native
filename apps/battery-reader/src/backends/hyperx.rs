//! HyperX battery queries, without audio settings writes.
use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

mod alpha_wireless;

pub struct HyperX;

fn control(i: &HidInterface) -> bool {
    i.vendor_id == 0x03f0
        && i.product_id == 0x08be
        && i.usage_page == 0xff13
        && i.usage == 0xff00
        && i.input_len == 64
        && i.output_len == 64
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Query {
    Connection,
    Battery,
}

impl Query {
    fn command(self) -> (u8, u8) {
        match self {
            Self::Connection => (0x52, 1),
            Self::Battery => (0x50, 2),
        }
    }

    fn packet(self) -> [u8; 64] {
        let mut packet = [0; 64];
        (packet[0], packet[1]) = self.command();
        packet
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Reply {
    Connection(bool),
    Battery(Battery),
    Rejected,
}

fn reply(frame: &[u8], query: Query) -> Option<Reply> {
    if frame.len() != 64 {
        return None;
    }
    let (command, subcommand) = query.command();
    if frame[..2] == [0xff, 2] && frame[14..16] == [command, subcommand] {
        return Some(Reply::Rejected);
    }
    // ACKs, command echoes, FB notifications and other commands are not data.
    if frame[..2] != [command + 1, subcommand] {
        return None;
    }
    match query {
        Query::Connection => match frame[2] {
            0 => Some(Reply::Connection(false)),
            1 => Some(Reply::Connection(true)),
            _ => None,
        },
        Query::Battery => {
            if frame[2] > 100 {
                return None;
            }
            let charging = match frame[3] {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            };
            // Bytes 6/7 are little-endian voltage. A bit in the low voltage byte
            // changes with charge level and cannot establish charging state.
            let voltage = u16::from_le_bytes([frame[6], frame[7]]);
            Some(Reply::Battery(Battery {
                percent: Some(frame[2]),
                estimated_percent: None,
                charging,
                voltage_mv: (!matches!(voltage, 0 | 0xffff)).then_some(voltage),
                approximate: false,
                level: None,
            }))
        }
    }
}

fn query(device: &mut HidDevice, interface: &HidInterface, command: Query) -> Option<Reply> {
    let started = Instant::now();
    let response = device.transact(&command.packet(), 800, |r| reply(r, command).is_some());
    let parsed = response.as_deref().and_then(|r| reply(r, command));
    trace::record(
        interface,
        BackendId::HyperX,
        match command {
            Query::Connection => "query-connection",
            Query::Battery => "query-battery",
        },
        u16::from(command.command().0),
        command.command().1,
        64,
        response.as_ref().map_or(0, Vec::len),
        started,
        match &parsed {
            Some(Reply::Rejected) => trace::Outcome::Rejected(2),
            Some(_) => trace::Outcome::Ok,
            None => trace::Outcome::NoReply,
        },
    );
    parsed
}

struct Sample {
    connected: bool,
    battery: Option<Battery>,
    measured: Option<Instant>,
}

fn sample(mut query: impl FnMut(Query) -> Option<Reply>) -> Option<Sample> {
    let connected = match query(Query::Connection) {
        Some(Reply::Connection(connected)) => connected,
        _ => return None,
    };
    let mut sample = Sample {
        connected,
        battery: None,
        measured: None,
    };
    if !connected {
        return Some(sample);
    }
    let Some(Reply::Battery(battery)) = query(Query::Battery) else {
        return Some(sample);
    };
    let measured = Instant::now();
    // The base station can retain a previous battery after the headset powers
    // off. Reconfirm connection before publishing a newly measured percentage.
    match query(Query::Connection) {
        Some(Reply::Connection(true)) => {
            sample.battery = Some(battery);
            sample.measured = Some(measured);
        }
        Some(Reply::Connection(false)) => sample.connected = false,
        _ => (), // Unconfirmed completion cannot renew the previous sample.
    }
    Some(sample)
}

fn snapshot(target: &Target, sample: Sample) -> Snapshot {
    Snapshot {
        target: target.clone(),
        connected: sample.connected,
        battery_unavailable: !sample.connected,
        battery: sample.battery,
        battery_at: sample.measured,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    }
}

impl DeviceBackend for HyperX {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        let mut targets: Vec<_> = interfaces
            .iter()
            .filter(|i| control(i))
            .map(|i| {
                let mut target = Target::new(BackendId::HyperX, i, 0);
                target.name = "HyperX Cloud Alpha 2 Wireless".into();
                target.family = DeviceFamily::Headset;
                target
            })
            .collect();
        targets.extend(cloud_ii::discover_with(interfaces, |interface| {
            cloud_ii::proven(api, interface)
        }));
        targets.extend(alpha_wireless::discover(api, interfaces));
        Ok(targets)
    }

    fn read(&self, api: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        let interface = target.hid()?;
        if alpha_wireless::control_group(interface).is_some() {
            return alpha_wireless::read(api, target);
        }
        if cloud_ii::control_group(interface).is_some() {
            return cloud_ii::read(api, target);
        }
        if !control(interface) {
            return Err(crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into());
        }
        let lock = channel::lock(&interface.path);
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut device = HidDevice::open(interface)?;
        let sample = sample(|command| query(&mut device, interface, command))
            .ok_or_else(|| crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试"))?;
        Ok(snapshot(target, sample))
    }
}

mod cloud_ii {
    use super::*;
    use std::collections::BTreeMap;

    // Protocol facts: Sapd/HeadsetControl@32facec14215d3fb6c4b1db0d3b28e0b8d20aa5a,
    // lib/devices/hyperx_cloud_2_wireless.hpp (GPL-3.0; no implementation copied).
    // Reset hazard / charge states: LennardKittner/HyperHeadset@3652a5de38c100842e4b2f882af0e04897804638,
    // src/devices/{cloud_ii_wireless_dts,mod}.rs (MIT).
    const REPORT_ID: u8 = 6;
    const INPUT_LENGTH: u16 = 20;
    const OUTPUT_LENGTH: u16 = 52;

    pub(super) fn control_group(interface: &HidInterface) -> Option<String> {
        if interface.vendor_id != 0x03f0
            || !matches!(interface.product_id, 0x0696 | 0x018b)
            || interface.usage_page != 0xff90
            || interface.usage != 0x0303
            || interface.input_len != INPUT_LENGTH
            || !matches!(interface.output_len, 20 | OUTPUT_LENGTH)
        {
            return None;
        }
        let path = interface.path.to_ascii_lowercase();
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
        let product = format!("pid_{:04x}", interface.product_id);
        for (prefix, expected) in [("vid_", "vid_03f0"), ("pid_", product.as_str())] {
            let actual: Vec<_> = fields
                .iter()
                .copied()
                .filter(|field| field.starts_with(prefix))
                .collect();
            if actual != [expected] {
                return None;
            }
        }
        let mi: Vec<_> = fields
            .iter()
            .copied()
            .filter(|field| field.starts_with("mi_"))
            .collect();
        if !matches!(mi.as_slice(), ["mi_00"] | ["mi_03"]) {
            return None;
        }
        let collections: Vec<_> = fields
            .iter()
            .filter_map(|field| field.strip_prefix("col"))
            .collect();
        let instance = match collections.as_slice() {
            [] => parts[2],
            [collection]
                if collection.len() == 2
                    && collection.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
            {
                let (instance, index) = parts[2].rsplit_once('&')?;
                if instance.split('&').count() < 2
                    || index.len() != 4
                    || !index.starts_with("00")
                    || !index.bytes().all(|byte| byte.is_ascii_hexdigit())
                {
                    return None;
                }
                instance
            }
            _ => return None,
        };
        let hardware = fields
            .into_iter()
            .filter(|field| !field.starts_with("col"))
            .collect::<Vec<_>>()
            .join("&");
        Some(format!("{}#{hardware}#{instance}#{}", parts[0], parts[3]))
    }

    pub(super) fn proven(api: &HidApi, interface: &HidInterface) -> bool {
        control_group(interface).is_some()
            && descriptor::Descriptor::open(api, interface).is_some_and(|caps| {
                caps.single_input_output_report_ids(interface, INPUT_LENGTH, interface.output_len)
                    == Some((REPORT_ID, REPORT_ID))
            })
    }

    pub(super) fn discover_with(
        interfaces: &[HidInterface],
        mut proof: impl FnMut(&HidInterface) -> bool,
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
            .iter()
            .filter(|(interface, group)| counts[group] == 1 && proof(interface))
            .map(|(interface, _)| {
                let mut target = Target::new(BackendId::HyperX, interface, 0);
                target.name = "HyperX Cloud II Wireless".into();
                target.family = DeviceFamily::Headset;
                target
            })
            .collect()
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Query {
        Battery,
        Charging,
    }

    impl Query {
        fn command(self) -> u8 {
            match self {
                Self::Battery => 2,
                Self::Charging => 3,
            }
        }

        fn packet(self, length: u16) -> Vec<u8> {
            let mut packet = vec![0; usize::from(length)];
            packet[..4].copy_from_slice(&[REPORT_ID, 0xff, 0xbb, self.command()]);
            packet
        }
    }

    #[derive(Debug, PartialEq, Eq)]
    enum Reply {
        Battery(Option<Battery>),
        Charging(Option<bool>),
    }

    fn reply(frame: &[u8], query: Query) -> Option<Reply> {
        // Both lengths include numbered Report ID 06; there is no extra zero slot.
        if frame.len() != usize::from(INPUT_LENGTH)
            || !frame.starts_with(&[REPORT_ID, 0xff, 0xbb, query.command()])
        {
            return None;
        }
        Some(match query {
            Query::Battery => {
                let voltage = u16::from_be_bytes([frame[5], frame[6]]);
                let voltage = (!matches!(voltage, 0 | 0xffff)).then_some(voltage);
                // A zero-filled reply/shortened echo cannot prove an empty battery.
                let measured = frame[7] <= 100 && (frame[7] != 0 || voltage.is_some());
                Reply::Battery(measured.then_some(Battery {
                    percent: Some(frame[7]),
                    estimated_percent: None,
                    charging: None,
                    voltage_mv: voltage,
                    approximate: false,
                    level: None,
                }))
            }
            Query::Charging => Reply::Charging(match frame[4] {
                0 | 2 => Some(false),
                1 => Some(true),
                _ => None,
            }),
        })
    }

    fn query(device: &mut HidDevice, interface: &HidInterface, command: Query) -> Option<Reply> {
        let started = Instant::now();
        let response = device.transact_with_input_report(
            &command.packet(interface.output_len),
            REPORT_ID,
            1000,
            |frame| reply(frame, command).is_some(),
        );
        let parsed = response.as_deref().and_then(|frame| reply(frame, command));
        trace::record(
            interface,
            BackendId::HyperX,
            match command {
                Query::Battery => "cloud-ii-battery",
                Query::Charging => "cloud-ii-charging",
            },
            0xffbb,
            command.command(),
            usize::from(interface.output_len),
            response.as_ref().map_or(0, Vec::len),
            started,
            match &parsed {
                Some(Reply::Battery(Some(_)) | Reply::Charging(Some(_))) => trace::Outcome::Ok,
                Some(_) => trace::Outcome::InvalidData,
                None => trace::Outcome::NoReply,
            },
        );
        parsed
    }

    fn sample(mut query: impl FnMut(Query) -> Option<Reply>) -> Option<(Battery, Instant)> {
        let mut battery = match query(Query::Battery) {
            Some(Reply::Battery(battery)) => battery,
            _ => None,
        };
        let mut measured = Instant::now();
        let charging = match query(Query::Charging) {
            Some(Reply::Charging(charging)) => charging,
            _ => None,
        };
        if let Some(battery) = &mut battery {
            battery.charging = charging;
        } else if charging == Some(true) {
            battery = Some(Battery {
                percent: None,
                estimated_percent: None,
                charging,
                voltage_mv: None,
                approximate: false,
                level: None,
            });
            measured = Instant::now();
        }
        battery.map(|battery| (battery, measured))
    }

    fn read_with(
        target: &Target,
        query: impl FnMut(Query) -> Option<Reply>,
    ) -> Result<Snapshot, String> {
        let (battery, measured) = sample(query).ok_or_else(|| {
            crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string()
        })?;
        Ok(Snapshot {
            target: target.clone(),
            connected: true,
            battery_unavailable: false,
            battery: Some(battery),
            battery_at: Some(measured),
            dpi: Dpi::default(),
            polling_rate: Default::default(),
            sensor_mode: Default::default(),
        })
    }

    pub(super) fn read(api: &HidApi, target: &Target) -> Result<Snapshot, String> {
        let interface = target.hid()?;
        if !proven(api, interface) {
            return Err(crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into());
        }
        let lock = channel::lock(&interface.path);
        let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut device = HidDevice::open(interface)?;
        // Command 01 can reset audio state. Silence is a failed read, not proof of offline.
        read_with(target, |command| query(&mut device, interface, command))
    }
}
