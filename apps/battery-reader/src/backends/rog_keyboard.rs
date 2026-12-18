//! Azoth on OMNI uses the keyboard collection and 12:01, independently of mouse settings.
use super::*;
use crate::hid::{self, HidDevice};
use std::time::Instant;

pub struct RogKeyboard;
const AZOTH: u16 = 0x1a85;
const KEYBOARD_REPORT: u8 = 2;
const LENGTH: u16 = 64;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn control(i: &HidInterface, keyboard: bool) -> bool {
    let (page, collection) = if keyboard {
        (0xff00, "col02")
    } else {
        (0xff02, "col01")
    };
    i.vendor_id == hid::VID_ASUS
        && i.product_id == hid::PID_DONGLE
        && i.usage_page == page
        && i.usage == 1
        && i.input_len == LENGTH
        && i.output_len == LENGTH
        && i.feature_len == 0
        && i.path
            .to_ascii_lowercase()
            .split('#')
            .nth(1)
            .is_some_and(|part| {
                let fields: Vec<_> = part.split('&').collect();
                fields.contains(&"mi_02") && fields.contains(&collection)
            })
}

fn proven(api: &HidApi, i: &HidInterface, keyboard: bool) -> bool {
    control(i, keyboard)
        && descriptor::Descriptor::open(api, i).is_some_and(|d| {
            d.only_input_output_report(i, if keyboard { KEYBOARD_REPORT } else { 1 }, LENGTH)
        })
}

fn pairs(interfaces: &[HidInterface]) -> Vec<(&HidInterface, &HidInterface)> {
    interfaces
        .iter()
        .filter(|i| control(i, true))
        .filter_map(|keyboard| {
            let group = channel::collection_group(keyboard);
            let members: Vec<_> = interfaces
                .iter()
                .filter(|i| channel::collection_group(i) == group)
                .collect();
            if members.iter().filter(|i| control(i, true)).count() != 1 {
                return None;
            }
            let management: Vec<_> = members.into_iter().filter(|i| control(i, false)).collect();
            let [management] = management.as_slice() else {
                return None;
            };
            Some((keyboard, *management))
        })
        .collect()
}

fn paired(frame: &[u8]) -> bool {
    frame.len() == usize::from(LENGTH)
        && hid::parse_pairing_table(frame, &[AZOTH]) == Some(KEYBOARD_REPORT)
}

fn request(keyboard: bool) -> [u8; LENGTH as usize] {
    let mut packet = [0; LENGTH as usize];
    packet[..3].copy_from_slice(if keyboard {
        &[KEYBOARD_REPORT, 0x12, 1]
    } else {
        &[1, 0xa0, 0]
    });
    packet
}

fn battery(frame: &[u8]) -> Option<Battery> {
    if frame.len() != usize::from(LENGTH)
        || frame[..3] != [KEYBOARD_REPORT, 0x12, 1]
        || frame[6] > 100
        || frame == request(true)
    {
        return None;
    }
    Some(Battery {
        percent: Some(frame[6]),
        charging: match frame[9] {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        },
        estimated_percent: None,
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

fn target(i: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::RogKeyboard, i, KEYBOARD_REPORT);
    target.name = "ROG Azoth (OMNI)".into();
    target.family = DeviceFamily::Keyboard;
    target
}

fn exchange(i: &HidInterface, keyboard: bool) -> Option<Vec<u8>> {
    let started = Instant::now();
    let result = HidDevice::open(i).ok().and_then(|mut device| {
        device.transact_with_input_report(
            &request(keyboard),
            if keyboard { KEYBOARD_REPORT } else { 1 },
            1200,
            |frame| {
                if keyboard {
                    battery(frame).is_some()
                } else {
                    frame.len() == usize::from(LENGTH) && frame.starts_with(&[1, 0xa0, 0])
                }
            },
        )
    });
    trace::record(
        i,
        BackendId::RogKeyboard,
        if keyboard {
            "query-battery"
        } else {
            "query-pairing-table"
        },
        if keyboard { 0x12 } else { 0xa0 },
        u8::from(keyboard),
        usize::from(LENGTH),
        result.as_ref().map_or(0, Vec::len),
        started,
        if result.is_some() {
            trace::Outcome::Ok
        } else {
            trace::Outcome::NoReply
        },
    );
    result
}

fn read_with(
    target: &Target,
    mut ask: impl FnMut(bool) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    if target.backend != BackendId::RogKeyboard
        || target.address != KEYBOARD_REPORT
        || !control(target.hid()?, true)
    {
        return Err(UNAVAILABLE.into());
    }
    if !ask(false).as_deref().is_some_and(paired) {
        return Err(UNAVAILABLE.into());
    }
    let frame = ask(true).ok_or(UNAVAILABLE)?;
    let battery = battery(&frame).ok_or(UNAVAILABLE)?;
    let measured = Instant::now();
    if !ask(false).as_deref().is_some_and(paired) {
        return Err(UNAVAILABLE.into());
    }
    Ok(Snapshot {
        target: target.clone(),
        battery: Some(battery),
        battery_at: Some(measured),
        connected: true,
        battery_unavailable: false,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

impl DeviceBackend for RogKeyboard {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        let mut targets = Vec::new();
        for (keyboard, management) in pairs(interfaces) {
            let lock = command_channel_lock(keyboard);
            let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
            if proven(api, keyboard, true)
                && proven(api, management, false)
                && exchange(management, false).as_deref().is_some_and(paired)
            {
                targets.push(target(keyboard));
            }
        }
        Ok(targets)
    }

    fn read(&self, api: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        let original = target.hid()?;
        let interfaces = enumeration::scan(api)?.interfaces;
        let (keyboard, management) = pairs(&interfaces)
            .into_iter()
            .find(|(keyboard, _)| keyboard.path.eq_ignore_ascii_case(&original.path))
            .ok_or(UNAVAILABLE)?;
        let lock = command_channel_lock(keyboard);
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        if !proven(api, keyboard, true) || !proven(api, management, false) {
            return Err(UNAVAILABLE.into());
        }
        read_with(target, |query_keyboard| {
            exchange(
                if query_keyboard { keyboard } else { management },
                query_keyboard,
            )
        })
    }
}
