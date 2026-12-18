use super::{Batch, Device, Issue, Kind, Level, pnp};
use std::{collections::BTreeMap, time::Instant};
use windows_sys::{
    Win32::{Devices::Properties::*, Foundation::DEVPROPKEY},
    core::GUID,
};

const BATTERY: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5),
    pid: 2,
};
const BATTERY_LIFE: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x49cd1f76_5626_4b17_a4e8_18b4aa1a2213),
    pid: 10,
};
const CONNECTED: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x83da6326_97a6_4088_9453_a1923f573b29),
    pid: 15,
};
const CLASS: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x2bd67d8b_8beb_48d5_87e0_6cda3428040a),
    pid: 10,
};

fn number(node: u32, key: DEVPROPKEY) -> Option<u32> {
    let mut bytes = [0; 4];
    match pnp::property(node, key, &mut bytes)? {
        (DEVPROP_TYPE_BYTE, 1) => Some(bytes[0].into()),
        (DEVPROP_TYPE_UINT32, 4) => Some(u32::from_le_bytes(bytes)),
        _ => None,
    }
}

fn kind(node: u32, name: &str) -> Kind {
    let category = pnp::text(node, DEVPKEY_DeviceContainer_Category).unwrap_or_default();
    let hints = format!("{category} {name}").to_lowercase();
    for (kind, tokens) in [
        (Kind::Keyboard, &["keyboard", "键盘", "鍵盤", "mx keys"][..]),
        (Kind::Mouse, &["mouse", "鼠标", "滑鼠", "mx master"]),
        (Kind::Gamepad, &["gaming", "gamepad", "controller", "手柄"]),
        (
            Kind::Microphone,
            &["microphone", "dji mic", "麦克风", "麥克風"],
        ),
        (
            Kind::Headphones,
            &["headset", "headphone", "buds", "airpods", "耳机", "耳機"],
        ),
        (Kind::Speaker, &["speaker", "音箱", "音響"]),
    ] {
        if tokens.iter().any(|&s| hints.contains(s)) {
            return kind;
        }
    }
    let class = number(node, CLASS).unwrap_or_default();
    match ((class >> 8) & 31, (class >> 2) & 63) {
        (4, 5) => Kind::Speaker,
        (4, 4) => Kind::Microphone,
        (4, _) => Kind::Headphones,
        (5, 1 | 2) => Kind::Gamepad,
        (5, 16..=31) => Kind::Keyboard,
        (5, 32..=47) => Kind::Mouse,
        _ => Kind::Other,
    }
}

#[derive(Default)]
struct Peripheral {
    // A headset's hands-free service can be idle while the root is connected.
    root: Option<(Option<bool>, u32)>,
    battery: Option<(Option<bool>, u32, u8)>,
}

fn rank(connected: Option<bool>) -> u8 {
    match connected {
        Some(true) => 2,
        None => 1,
        Some(false) => 0,
    }
}

impl Peripheral {
    fn device(self, container: Option<[u8; 16]>) -> Option<Device> {
        let connected = self
            .root
            .and_then(|r| r.0)
            .or_else(|| self.battery.and_then(|r| r.0));
        if connected == Some(false) || (connected.is_none() && self.battery.is_none()) {
            return None;
        }
        let node = self
            .root
            .map(|r| r.1)
            .or_else(|| self.battery.map(|r| r.1))?;
        let name = pnp::text(node, DEVPKEY_Device_FriendlyName)
            .or_else(|| pnp::text(node, DEVPKEY_NAME))
            .or_else(|| pnp::text(node, DEVPKEY_Device_DeviceDesc))?;
        Some(Device {
            kind: kind(node, &name),
            name,
            level: self.battery.map_or(Level::Unknown, |r| Level::Percent(r.2)),
            container,
        })
    }
}

pub(super) fn read(deadline: Instant) -> Batch {
    let mut groups = BTreeMap::<_, Peripheral>::new();
    let mut result = Batch::default();
    'buses: for bus in ["BTHLE", "BTHENUM", "BTHLEDEVICE"] {
        let Some(ids) = pnp::devices(bus) else {
            result.issue = Some(Issue::Incomplete);
            continue;
        };
        for id in ids {
            if Instant::now() >= deadline || groups.len() >= 128 {
                result.issue = Some(Issue::Incomplete);
                break 'buses;
            }
            let Some(node) = pnp::locate(&id) else {
                continue;
            };
            let root = id
                .split('\\')
                .nth(1)
                .is_some_and(|s| s.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("DEV_")));
            let percent = [BATTERY, BATTERY_LIFE]
                .into_iter()
                .find_map(|key| number(node, key).filter(|&n| n <= 100));
            if !root && percent.is_none() {
                continue;
            }
            let mut flag = [0];
            let online = (pnp::property(node, CONNECTED, &mut flag)
                == Some((DEVPROP_TYPE_BOOLEAN, 1)))
            .then_some(flag[0] != 0);
            let key = pnp::container(node).ok_or(node);
            let group = groups.entry(key).or_default();
            if root && group.root.is_none_or(|r| online > r.0) {
                group.root = Some((online, node));
            }
            if let Some(n) = percent
                && group.battery.is_none_or(|r| rank(online) > rank(r.0))
            {
                group.battery = Some((online, node, n as u8));
            }
        }
    }
    for (key, group) in groups {
        if let Some(device) = group.device(key.ok()) {
            result.devices.push(device);
        }
    }
    result.devices.sort_by(|a, b| a.name.cmp(&b.name));
    result
}
