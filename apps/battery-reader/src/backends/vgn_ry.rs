//! VGN ryMs receiver status. F7 is the only transmitted command.
use super::*;
use std::time::{Duration, Instant};

pub struct VgnRy;
const LENGTH: u16 = 65;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn model(pid: u16) -> Option<&'static str> {
    Some(match pid {
        0x1a04 => "VGN Dragonfly3 Pro Max",
        0x1a08 => "VGN Dragonfly Y2 V2 Pro Max",
        0x1a13 => "VGN Dragonfly F1 V2 Pro Max",
        0x1a25 => "VGN Dragonfly3 Ultra",
        0x1a2b => "VGN Dragonfly F1 V5 Ultra",
        0x1a41 => "VGN Dragonfly F2 V2 Ultra",
        _ => return None,
    })
}

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x391d && model(i.product_id).is_some() && i.usage_page == 0xffff && i.usage == 2
}

fn control(i: &HidInterface) -> bool {
    if !management(i) || i.feature_len != LENGTH {
        return false;
    }
    // All six receiver entries in VGN HUB bind this exact USB interface/collection.
    let path = i.path.to_ascii_lowercase();
    let Some(hardware) = path.split('#').nth(1) else {
        return false;
    };
    let fields: Vec<_> = hardware.split('&').collect();
    fields.contains(&"mi_01") && fields.contains(&"col01")
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    channel::unique_controls(interfaces, control, management, channel::collection_group)
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    control(i)
        && descriptor::Descriptor::open(api, i).is_some_and(|d| {
            d.feature_reports(i, LENGTH, &[0], &[0]) && d.feature_byte_report(i, 0, LENGTH)
        })
}

fn target(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::VgnRy, i, 0);
    t.name = model(i.product_id).unwrap_or("VGN Mouse").into();
    t.family = DeviceFamily::Mouse;
    t
}

fn request() -> [u8; LENGTH as usize] {
    let mut r = [0; LENGTH as usize];
    r[1] = 0xf7;
    r[8] = 0x08; // 0xff minus the sum of the seven command bytes.
    r
}

#[derive(Debug, PartialEq, Eq)]
enum Reply {
    Battery(u8),
    Sleeping,
}

fn reply(r: &[u8]) -> Option<Reply> {
    if r.len() != usize::from(LENGTH)
        || r[..2] != [0, 0]
        || r[1..].iter().all(|b| *b == 0)
        || r[3] > 100
    {
        return None;
    }
    match r[5] {
        0 => Some(Reply::Battery(r[3])),
        1 => Some(Reply::Sleeping),
        _ => None,
    }
}

fn read_with(
    t: &Target,
    exchange: impl FnOnce(&[u8]) -> Result<Vec<u8>, String>,
) -> Result<Snapshot, String> {
    let i = &t.interface;
    if t.backend != BackendId::VgnRy || !control(i) {
        return Err(UNAVAILABLE.into());
    }
    let r = exchange(&request())?;
    let state = reply(&r).ok_or(UNAVAILABLE)?;
    let mut target = target(i);
    target.verified_identity = true;
    let battery = match state {
        Reply::Battery(percent) => Some(Battery::reported(percent)),
        Reply::Sleeping => None,
    };
    Ok(Snapshot {
        target,
        battery_at: battery.as_ref().map(|_| Instant::now()),
        battery,
        battery_unavailable: state == Reply::Sleeping,
        connected: state != Reply::Sleeping,
    })
}

impl DeviceBackend for VgnRy {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(channel::discover(
            api,
            candidates(interfaces),
            proven,
            target,
        ))
    }

    fn read(&self, api: &HidApi, t: &Target) -> Result<Snapshot, String> {
        let i = &t.interface;
        if t.backend != BackendId::VgnRy || !proven(api, i) {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&channel::collection_group(i));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        read_with(t, |request| {
            let response = (|| {
                let mut channel = feature::FeatureChannel::open(i)?;
                channel.send(request, 500)?;
                std::thread::sleep(Duration::from_millis(60));
                channel.receive(0, 500)
            })();
            response
        })
    }
}
