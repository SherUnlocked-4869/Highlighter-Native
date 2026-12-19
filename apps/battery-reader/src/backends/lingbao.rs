//! Lingbao M1 Pro 088D:052F receiver: one read-only Feature 0F query.
//! Receiver replies do not prove that the paired mouse is awake or RF-online.
use super::*;
use std::time::Instant;

pub struct Lingbao;
const REPORT_ID: u8 = 0x0f;
const REPORT_LENGTH: u16 = 33;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x088d && i.product_id == 0x052f && i.usage_page == 0xff00 && i.usage == 1
}

fn device_instance(i: &HidInterface) -> Option<String> {
    parent_control::instance(i, management, |fields| {
        parent_control::standard_fields(fields, "vid_088d", "pid_052f")
    })
}

fn eligible(i: &HidInterface) -> bool {
    i.product == "Wireless-Receiver"
        && i.feature_len == REPORT_LENGTH
        && device_instance(i).is_some_and(|instance| {
            instance
                .split('\\')
                .nth(1)
                .is_some_and(|fields| fields.split('&').any(|field| field == "mi_01"))
        })
}

fn physical_parent_name(name: &str) -> bool {
    parent_control::physical_parent(name, "vid_088d", "pid_052f")
}

fn usb_parent(i: &HidInterface) -> Option<String> {
    channel::usb_parent(&device_instance(i)?, physical_parent_name)
}

fn report_proof(api: &HidApi, i: &HidInterface) -> bool {
    if !eligible(i) {
        return false;
    }
    descriptor::Descriptor::open(api, i).is_some_and(|d| {
        d.feature_reports(i, REPORT_LENGTH, &[REPORT_ID], &[REPORT_ID])
            && d.feature_byte_report(i, REPORT_ID, REPORT_LENGTH)
    })
}

fn select_with(
    interfaces: &[HidInterface],
    parent: impl FnMut(&HidInterface) -> Option<String>,
    mut proof: impl FnMut(&HidInterface) -> bool,
) -> Vec<(&HidInterface, String)> {
    parent_control::select(
        interfaces,
        management,
        parent,
        physical_parent_name,
        |i, parent| (eligible(i) && proof(i)).then_some((i, parent)),
    )
}

fn target(i: &HidInterface, parent: &str) -> Target {
    let mut t = Target::new(BackendId::Lingbao, i, 0);
    t.key = crate::device::stable_key(&format!("lingbao:{parent}"));
    t.name = "Lingbao M1 Pro".into();
    t.family = DeviceFamily::Mouse;
    t
}

#[derive(Debug, PartialEq, Eq)]
enum Reply {
    Percent(u8),
    ChargingPlaceholder,
}

fn parse(r: &[u8]) -> Option<Reply> {
    if r.len() != usize::from(REPORT_LENGTH)
        || r[0] != REPORT_ID
        || &r[7..11] != b"M536"
        || &r[13..15] != b"LX"
    {
        return None;
    }
    match r[19] {
        0 if (1..=100).contains(&r[18]) => Some(Reply::Percent(r[18])),
        // Published charging observations report a fixed 100 here. Do not
        // publish it as a measurement or extend a previous sample's lifetime.
        1 => Some(Reply::ChargingPlaceholder),
        _ => None,
    }
}

fn read_with(
    t: &Target,
    get_feature: impl FnOnce(u8, u16) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let i = &t.interface;
    if t.backend != BackendId::Lingbao || !eligible(i) {
        return Err(UNAVAILABLE.into());
    }
    // The callback exposes only a GET operation; no request payload or write
    // handle is needed. Failure and placeholders do not cause an extra query.
    let response = get_feature(REPORT_ID, REPORT_LENGTH).ok_or(UNAVAILABLE)?;
    let Some(Reply::Percent(percent)) = parse(&response) else {
        return Err(UNAVAILABLE.into());
    };
    let mut target = t.clone();
    target.verified_identity = true;
    Ok(Snapshot {
        target,
        battery: Some(Battery::reported(percent)),
        battery_at: Some(Instant::now()),
        battery_unavailable: false,
        // The current snapshot schema has no unknown connection state. This
        // means an accepted receiver reply, not independent mouse RF evidence.
        connected: true,
    })
}

impl DeviceBackend for Lingbao {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(
            select_with(interfaces, usb_parent, |i| report_proof(api, i))
                .into_iter()
                .map(|(i, parent)| target(i, &parent))
                .collect(),
        )
    }

    fn read(&self, api: &HidApi, t: &Target) -> Result<Snapshot, String> {
        if t.backend != BackendId::Lingbao {
            return Err(UNAVAILABLE.into());
        }
        // Re-enumerate and prove the actual USB parent and report on every read.
        let interfaces = crate::hid::enumerate_all_report(api)?.interfaces;
        let candidates = select_with(&interfaces, usb_parent, |i| report_proof(api, i));
        let (i, parent) = candidates
            .into_iter()
            .find(|(i, _)| i.path.eq_ignore_ascii_case(&t.interface.path))
            .ok_or(UNAVAILABLE)?;
        let current = target(i, &parent);
        if current.key != t.key {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&parent);
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        read_with(&current, |id, _length| {
            crate::hid::query_report(i, id, true, 1_000)
        })
    }
}
