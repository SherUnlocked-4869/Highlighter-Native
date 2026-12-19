//! ROG 单次读取。身份校验跨越电量查询，避免接收器切换设备时串读。
use super::*;
use crate::hid::{is_nak, HidDevice, DEFAULT_TIMEOUT_MS};

pub struct Rog;

#[derive(Default)]
struct Identity {
    serial: Option<String>,
    mac: Option<String>,
}

impl Identity {
    fn read(device: &mut HidDevice, report_id: u8) -> Self {
        let mut ask = |cmd, sub, tail: &[u8]| {
            device
                .xfer(report_id, cmd, sub, tail, DEFAULT_TIMEOUT_MS)
                .filter(|frame| frame.starts_with(&[report_id, cmd, sub]))
        };
        let serial = ask(0x12, 0x12, &[2, 0])
            .and_then(|frame| {
                let text: String = frame
                    .get(5..)?
                    .iter()
                    .take_while(|&&b| (0x20..0x7f).contains(&b))
                    .map(|&b| b as char)
                    .collect();
                Some(text.trim().to_owned())
            })
            .filter(|s| !s.is_empty());
        let mac = ask(0xfb, 0x02, &[0, 0]).and_then(|frame| {
            let b = frame.get(6..12)?;
            if b == [0; 6] || b == [0xff; 6] {
                return None;
            }
            Some(format!(
                "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
                b[0], b[1], b[2], b[3], b[4], b[5]
            ))
        });
        Self { serial, mac }
    }

    // A mismatch in either field invalidates the sample. A missing field is
    // acceptable if another matches, or neither side has any identity.
    fn verified_id(&self, after: &Self) -> Result<Option<&str>, String> {
        let mut verified = None;
        let mut identified = false;
        for (before, after) in [(&self.serial, &after.serial), (&self.mac, &after.mac)] {
            match (before, after) {
                (Some(a), Some(b)) if a != b => {
                    return Err("读取过程中设备连接状态发生变化，请稍候刷新".into());
                }
                (Some(value), Some(_)) if verified.is_none() => verified = Some(value.as_str()),
                (None, None) => {}
                _ => identified = true,
            }
        }
        if verified.is_none() && identified {
            return Err("无法确认读取前后是否为同一台设备，已放弃本次更新".into());
        }
        Ok(verified)
    }
}

fn parse_energy(usb_id: (u16, u16), frame: &[u8]) -> Option<Battery> {
    if is_nak(frame) || frame.len() < 13 || frame[5] > 100 {
        return None;
    }
    let power = frame[5];
    let charging = frame[10] != 0;
    let mut battery = Battery::reading(Some(power), Some(charging));
    battery.voltage_mv = Some(u16::from_le_bytes([frame[8], frame[9]]));
    // Impact II reports a coarse 0..4 gauge. Zero without charging is offline.
    if matches!(usb_id, (0x0b05, 0x1949 | 0x1947)) {
        battery.level = Some(match power {
            0 if charging => BatteryLevel::Critical,
            1 => BatteryLevel::Low,
            2 => BatteryLevel::Medium,
            3 => BatteryLevel::Good,
            4 => BatteryLevel::Full,
            _ => return None,
        });
        battery.percent = None;
        battery.estimated_percent = Some(power * 25);
        battery.approximate = true;
    }
    Some(battery)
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

    fn read(&self, api: &HidApi, target: &Target) -> Result<Snapshot, String> {
        let link = crate::hid::open_links(api)?
            .into_iter()
            .find(|link| {
                link.iface.path == target.interface.path
                    && link.report_id == target.address
            })
            .ok_or("ROG 设备已断开")?;
        let mut device = HidDevice::open(&link.iface)?;
        let before = Identity::read(&mut device, link.report_id);
        let battery = device
            .xfer(link.report_id, 0x12, 0x07, &[0, 0], DEFAULT_TIMEOUT_MS)
            .and_then(|frame| parse_energy(device.usb_id(), &frame));
        let after = Identity::read(&mut device, link.report_id);
        let id = before.verified_id(&after)?;
        let mut target = target.clone();
        target.key = id
            .map(|value| crate::device::stable_key(&format!("device:{value}")))
            .unwrap_or_else(|| link.device_key());
        target.verified_identity = id.is_some();
        Ok(Snapshot {
            target,
            connected: battery.is_some(),
            battery,
            battery_unavailable: false,
            battery_at: Some(std::time::Instant::now()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_conflicting_or_one_sided_identity() {
        let id = |sn: &str, mac: &str| Identity {
            serial: (!sn.is_empty()).then(|| sn.into()),
            mac: (!mac.is_empty()).then(|| mac.into()),
        };
        let before = id("one", "AA");
        assert_eq!(before.verified_id(&id("one", "AA")).unwrap(), Some("one"));
        assert_eq!(before.verified_id(&id("", "AA")).unwrap(), Some("AA"));
        assert!(before.verified_id(&id("two", "AA")).is_err());
        assert!(before.verified_id(&id("one", "BB")).is_err());
        assert!(before.verified_id(&id("", "")).is_err());
        assert_eq!(id("", "").verified_id(&id("", "")).unwrap(), None);
    }

    #[test]
    fn distinguish_percent_from_impact_steps_and_reject_bad_frames() {
        let mut frame = [0u8; 13];
        let impact = (0x0b05, 0x1947);
        assert!(parse_energy(impact, &frame).is_none());
        frame[5] = 3;
        let gauge = parse_energy(impact, &frame)
            .unwrap()
            .display_percent()
            .unwrap();
        assert_eq!((gauge.value, gauge.approximate), (75, true));
        assert_eq!(
            parse_energy((0x0b05, 0x1b65), &frame).unwrap().percent,
            Some(3)
        );
        assert!(parse_energy(impact, &frame[..12]).is_none());
        frame[1..3].copy_from_slice(&[0xff, 0xaa]);
        assert!(parse_energy(impact, &frame).is_none());
    }
}
