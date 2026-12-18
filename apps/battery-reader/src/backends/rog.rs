//! ROG 深度适配沿用现有协议，独立于其他品牌的电量与 DPI 能力。
use super::*;

pub struct Rog;

pub(crate) fn identity_key(link: &crate::hid::Link, identity: &crate::proto::Identity) -> String {
    identity
        .device_id()
        .map(|id| crate::device::stable_key(&format!("device:{id}")))
        .unwrap_or_else(|| link.device_key())
}

pub fn fetch(
    link: &crate::hid::Link,
    detail: bool,
) -> Result<crate::snapshot::FetchOutcome, String> {
    let started = std::time::Instant::now();
    let mut device = crate::hid::HidDevice::open(&link.iface)?;
    let mut identity_frames = 0;
    let mut outcome = fetch_bound_with(
        &mut device,
        |device| {
            read_live_identity_with(link.report_id, |rid, cmd, sub, tail| {
                let frame = device.xfer(rid, cmd, sub, tail, crate::hid::DEFAULT_TIMEOUT_MS);
                if frame
                    .as_ref()
                    .is_some_and(|frame| !crate::hid::is_nak(frame))
                {
                    identity_frames += 1;
                }
                frame
            })
        },
        |device| crate::snapshot::fetch_light(device, link.report_id, &link.mode),
    )?;
    outcome.elapsed = started.elapsed();
    outcome.frames_read += identity_frames;
    trace::record(
        &link.iface,
        BackendId::Rog,
        "read-state",
        0x12,
        u8::from(detail),
        0,
        outcome.snapshot.frames.values().map(Vec::len).sum(),
        started,
        if outcome.snapshot.battery().is_some() {
            trace::Outcome::Ok
        } else if outcome.snapshot.frames.contains_key("12:07:00") {
            trace::Outcome::InvalidData
        } else {
            trace::Outcome::NoReply
        },
    );
    Ok(outcome)
}

fn read_live_identity_with(
    report_id: u8,
    mut ask: impl FnMut(u8, u8, u8, &[u8]) -> Option<Vec<u8>>,
) -> crate::proto::Identity {
    let mut identity = crate::proto::Identity::default();
    if let Some(frame) = ask(report_id, 0x12, 0x12, &[2, 0]) {
        if frame.starts_with(&[report_id, 0x12, 0x12]) {
            identity.mouse_sn = crate::proto::parse_sn(&frame);
        }
    }
    if let Some(frame) = ask(report_id, 0xFB, 0x02, &[0, 0]) {
        if frame.starts_with(&[report_id, 0xFB, 0x02]) {
            let mac = crate::proto::Identity {
                mouse_mac: crate::proto::parse_mac(&frame),
                ..Default::default()
            };
            identity.mouse_mac = mac.device_id().unwrap_or_default().to_string();
        }
    }
    identity
}

fn fetch_bound_with<Channel>(
    channel: &mut Channel,
    mut read_identity: impl FnMut(&mut Channel) -> crate::proto::Identity,
    read_sample: impl FnOnce(&mut Channel) -> crate::snapshot::FetchOutcome,
) -> Result<crate::snapshot::FetchOutcome, String> {
    let before = read_identity(channel);
    let mut outcome = read_sample(channel);
    let after = read_identity(channel);
    let middle = &outcome.snapshot.identity;
    if before.conflicts_with(&after)
        || before.conflicts_with(middle)
        || middle.conflicts_with(&after)
    {
        return Err("读取过程中设备连接状态发生变化，请稍候刷新".into());
    }
    let mut verified = crate::proto::Identity::default();
    if !before.mouse_sn.trim().is_empty() && before.mouse_sn.trim() == after.mouse_sn.trim() {
        verified.mouse_sn = before.mouse_sn.trim().to_string();
    }
    if let (Some(before), Some(after)) = (valid_mac(&before), valid_mac(&after)) {
        if before.eq_ignore_ascii_case(after) {
            verified.mouse_mac = before.to_ascii_uppercase();
        }
    }
    if verified.device_id().is_none()
        && (before.device_id().is_some()
            || after.device_id().is_some()
            || middle.device_id().is_some())
    {
        return Err("无法确认读取前后是否为同一台设备，已放弃本次更新".into());
    }
    if verified.device_id().is_some() && !before.same_device(&after) {
        return Err("前后两次识别到的设备信息不一致，请刷新重试".into());
    }
    let snapshot = std::sync::Arc::make_mut(&mut outcome.snapshot);
    snapshot.identity.mouse_sn = verified.mouse_sn;
    snapshot.identity.mouse_mac = verified.mouse_mac;
    snapshot.cache_key = None;
    if snapshot.identity.mouse_sn.is_empty() {
        snapshot.frames.remove("12:12:02");
    }
    if snapshot.identity.mouse_mac.is_empty() {
        snapshot.frames.remove("FB:02:00");
    }
    Ok(outcome)
}

fn valid_mac(identity: &crate::proto::Identity) -> Option<&str> {
    let mac = crate::proto::Identity {
        mouse_mac: identity.mouse_mac.clone(),
        ..Default::default()
    };
    mac.device_id().map(|_| identity.mouse_mac.trim())
}

impl DeviceBackend for Rog {
    fn discover(&self, api: &HidApi, _: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(crate::hid::open_links(api)?
            .iter()
            .map(|link| {
                let mut target = Target::new(BackendId::Rog, &link.iface, link.report_id);
                target.key = link.device_key();
                target
            })
            .collect())
    }

    fn read(&self, api: &HidApi, target: &Target, detail: bool) -> Result<Snapshot, String> {
        let link = crate::hid::open_links(api)?
            .into_iter()
            .find(|link| {
                target.hid().is_ok_and(|i| link.iface.path == i.path)
                    && link.report_id == target.address
            })
            .ok_or("ROG 设备已断开")?;
        let outcome = fetch(&link, detail)?;
        let state = &outcome.snapshot.state;
        let connected = outcome.snapshot.battery().is_some();
        let mut target = target.clone();
        let name = outcome.snapshot.identity.display_name();
        if !name.trim().is_empty() {
            target.name = name;
            target.family = crate::device::family_of(&target.name);
        }
        target.key = identity_key(&link, &outcome.snapshot.identity);
        target.verified_identity = outcome.snapshot.identity.device_id().is_some();
        let dpi = if target.family == DeviceFamily::Mouse
            && outcome.snapshot.parsed_frame("12:04:02")
            && (1..=4).contains(&state.active_stage)
        {
            Dpi {
                current: Some(
                    state.dpi(state.active_stage.saturating_sub(1).min(3) as usize) as u16,
                ),
                values: (crate::proto::DPI_MIN..=crate::proto::DPI_MAX)
                    .step_by(crate::proto::DPI_STEP as usize)
                    .map(|dpi| dpi as u16)
                    .collect(),
                writable: !link.read_only && target.verified_identity,
                ..Default::default()
            }
        } else {
            Dpi::default()
        };
        Ok(Snapshot {
            target,
            connected,
            battery_unavailable: false,
            battery_at: Some(std::time::Instant::now()),
            polling_rate: Default::default(),
            sensor_mode: Default::default(),
            dpi,
            battery: outcome.snapshot.battery(),
        })
    }
}
