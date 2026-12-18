//! Read-only Arctis/Nova B0 status. Model-specific layouts are documented in docs/PROTOCOLS.md.
use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct Nova;

const BATTERY_QUERY: [u8; 2] = [0, 0xb0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layout {
    Nova5,
    Nova7Percent,
    Nova7Level,
    Arctis7Plus,
}

fn model(pid: u16) -> Option<(&'static str, Layout)> {
    use Layout::*;
    Some(match pid {
        0x220e => ("Arctis 7+", Arctis7Plus),
        0x2212 => ("Arctis 7P+", Arctis7Plus),
        0x2216 => ("Arctis 7X+", Arctis7Plus),
        0x2232 => ("Arctis Nova 5", Nova5),
        0x2253 => ("Arctis Nova 5X", Nova5),
        0x2269 => ("Arctis Nova 3P Wireless", Nova5),
        0x226d => ("Arctis Nova 3X Wireless", Nova5),
        0x2202 => ("Arctis Nova 7", Nova7Level),
        0x2206 | 0x22a4 => ("Arctis Nova 7X", Nova7Level),
        0x220a => ("Arctis Nova 7P", Nova7Level),
        0x223a => ("Arctis Nova 7 Diablo IV", Nova7Level),
        0x227a => ("Arctis Nova 7 WoW Edition", Nova7Level),
        0x22a1 => ("Arctis Nova 7", Nova7Percent),
        0x227e => ("Arctis Nova 7 Gen 2", Nova7Percent),
        0x2258 | 0x229e | 0x22ad | 0x22a5 => ("Arctis Nova 7X", Nova7Percent),
        0x22a9 => ("Arctis Nova 7 Diablo IV", Nova7Percent),
        0x22a7 | 0x2298 => ("Arctis Nova 7P", Nova7Percent),
        _ => return None,
    })
}

fn control(i: &HidInterface) -> Option<(&'static str, Layout)> {
    if i.vendor_id != 0x1038
        || i.usage_page != 0xffc0
        || i.usage != 1
        || i.input_len != 65
        || i.output_len != 65
    {
        return None;
    }
    let model = model(i.product_id)?;
    if model.1 == Layout::Arctis7Plus {
        let path = i.path.to_ascii_lowercase();
        let hardware = path.split('#').nth(1)?;
        let mut interfaces = hardware.split('&').filter(|field| field.starts_with("mi_"));
        if interfaces.next() != Some("mi_03") || interfaces.next().is_some() {
            return None;
        }
    }
    Some(model)
}

fn confirmed(
    i: &HidInterface,
    mut prove_reports: impl FnMut(&HidInterface) -> bool,
) -> Option<(&'static str, Layout)> {
    let model = control(i)?;
    if model.1 == Layout::Arctis7Plus && !prove_reports(i) {
        return None;
    }
    Some(model)
}

fn unnumbered_reports(api: &HidApi, i: &HidInterface) -> bool {
    descriptor::Descriptor::open(api, i).is_some_and(|caps| caps.only_input_output_report(i, 0, 65))
}

fn candidates(
    interfaces: &[HidInterface],
    mut prove_reports: impl FnMut(&HidInterface) -> bool,
) -> Vec<Target> {
    interfaces
        .iter()
        .filter_map(|i| {
            let (name, _) = confirmed(i, &mut prove_reports)?;
            let mut target = Target::new(BackendId::Nova, i, 0);
            target.name = name.into();
            target.family = DeviceFamily::Headset;
            Some(target)
        })
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
enum Status {
    Offline,
    Online(Battery),
}

fn status(frame: &[u8], layout: Layout) -> Option<Status> {
    // Windows includes report ID 0; hidapi captures may omit it. Strip it once.
    let body = match frame {
        [0, rest @ ..] if frame.len() == 65 => rest,
        _ if frame.len() == 64 => frame,
        _ => return None,
    };
    if body[0] != 0xb0 || body[1..].iter().all(|byte| *byte == 0) {
        // A padded query is indistinguishable from an all-zero offline reply.
        // Leave that case to sample expiry instead of claiming disconnection.
        return None;
    }
    let (raw, charging) = match layout {
        Layout::Arctis7Plus => {
            match body[1] {
                1 => return Some(Status::Offline),
                0 | 2 | 3 => (),
                _ => return None,
            }
            (
                body[2],
                match body[3] {
                    0 => Some(false),
                    1 => Some(true),
                    _ => None,
                },
            )
        }
        Layout::Nova5 => {
            match body[1] {
                2 => return Some(Status::Offline),
                3 => (),
                _ => return None,
            }
            (
                body[3],
                match body[4] {
                    1 => Some(true),
                    3 => Some(false),
                    _ => None,
                },
            )
        }
        Layout::Nova7Level | Layout::Nova7Percent => {
            let charging = match body[3] {
                0 => return Some(Status::Offline),
                1 | 2 => Some(true),
                3 => Some(false),
                _ => return None,
            };
            (body[2], charging)
        }
    };
    let approximate = matches!(layout, Layout::Nova7Level | Layout::Arctis7Plus);
    let (percent, level) = if approximate {
        let level = match raw {
            0 => BatteryLevel::Critical,
            1 => BatteryLevel::Low,
            2 => BatteryLevel::Medium,
            3 => BatteryLevel::Good,
            4 => BatteryLevel::Full,
            _ => return None,
        };
        (None, Some(level))
    } else {
        if raw > 100 {
            return None;
        }
        (Some(raw), None)
    };
    Some(Status::Online(Battery {
        percent,
        estimated_percent: approximate.then(|| raw * 25),
        charging,
        voltage_mv: None,
        approximate,
        level,
    }))
}

fn snapshot(target: &Target, status: Status) -> Snapshot {
    let (connected, battery) = match status {
        Status::Offline => (false, None),
        Status::Online(battery) => (true, Some(battery)),
    };
    Snapshot {
        target: target.clone(),
        battery_unavailable: false,
        battery_at: battery.as_ref().map(|_| Instant::now()),
        battery,
        connected,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    }
}

fn response_snapshot(
    target: &Target,
    response: Option<&[u8]>,
    layout: Layout,
) -> Result<Snapshot, String> {
    let status = response
        .and_then(|frame| status(frame, layout))
        .ok_or_else(|| crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试"))?;
    Ok(snapshot(target, status))
}

impl DeviceBackend for Nova {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces, |i| unnumbered_reports(api, i)))
    }
    fn read(&self, api: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        let (_, layout) = confirmed(target.hid()?, |i| unnumbered_reports(api, i))
            .ok_or_else(|| crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试"))?;
        let lock = channel::lock(&target.hid()?.path);
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut device = HidDevice::open(target.hid()?)?;
        let started = Instant::now();
        let response = device.transact(&BATTERY_QUERY, 800, |r| status(r, layout).is_some());
        trace::record(
            target.hid()?,
            BackendId::Nova,
            "query-battery",
            0,
            0xb0,
            usize::from(target.hid()?.output_len),
            response.as_ref().map_or(0, Vec::len),
            started,
            if response.is_some() {
                trace::Outcome::Ok
            } else {
                trace::Outcome::NoReply
            },
        );
        response_snapshot(target, response.as_deref(), layout)
    }
}
