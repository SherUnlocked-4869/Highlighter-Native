//! Read-only GameSir Nova and Cyclone 2 receiver battery queries.
//!
//! Nova uses the unnumbered `FF7A` device-info exchange. Cyclone 2 uses
//! `FFF0:0040` Reports `0F/12`. Both are exact vendor collections and are
//! queried with fixed read-only commands only.

use super::*;
use crate::hid::HidDevice;

pub struct GameSir;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Model {
    Nova,
    Cyclone2,
}

const READ_TIMEOUT_MS: u32 = 1_000;

fn model(interface: &HidInterface) -> Option<Model> {
    if interface.vendor_id != 0x3537 {
        return None;
    }
    match interface.product_id {
        0x1098 | 0x100f | 0x1040
            if interface.usage_page == 0xff7a
                && interface.input_len >= 19
                && interface.output_len >= 3 =>
        {
            Some(Model::Nova)
        }
        0x100b
            if interface.usage_page == 0xfff0
                && interface.usage == 0x0040
                && interface.input_len == 64
                && interface.output_len == 64 =>
        {
            Some(Model::Cyclone2)
        }
        _ => None,
    }
}

fn proven(api: &HidApi, interface: &HidInterface) -> bool {
    let Some(selected) = model(interface) else {
        return false;
    };
    descriptor::Descriptor::open(api, interface).is_some_and(|caps| match selected {
        Model::Nova => {
            caps.single_input_output_report_ids(
                interface,
                interface.input_len,
                interface.output_len,
            ) == Some((0, 0))
        }
        Model::Cyclone2 => caps.only_reports(interface, 0x12, 64, 0x0f, 64),
    })
}

fn candidates<'a>(api: &HidApi, interfaces: &'a [HidInterface]) -> Vec<&'a HidInterface> {
    interfaces
        .iter()
        .filter(|interface| {
            proven(api, interface)
                && interfaces
                    .iter()
                    .filter(|other| {
                        proven(api, other)
                            && channel::collection_group(interface)
                                == channel::collection_group(other)
                    })
                    .count()
                    == 1
        })
        .collect()
}

fn nova_request() -> [u8; 3] {
    [0, 1, 1]
}

fn cyclone_request() -> [u8; 2] {
    [0x0f, 0x03]
}

fn nova_battery(reply: &[u8]) -> Option<Battery> {
    if reply.len() < 19 || reply[0] != 1 {
        return None;
    }
    match reply[18] {
        0..=100 => Some(Battery::reading(Some(reply[18]), Some(false))),
        0xff => Some(Battery::reading(None, Some(true))),
        _ => None,
    }
}

fn cyclone_battery(reply: &[u8]) -> Option<Battery> {
    if reply.len() != 64 || reply[0] != 0x12 || reply[35] > 1 || reply[36] > 100 {
        return None;
    }
    Some(Battery::reading(Some(reply[36]), Some(reply[35] == 1)))
}

fn target(interface: &HidInterface) -> Target {
    let selected = model(interface).expect("proven GameSir interface");
    let mut target = Target::new(BackendId::GameSir, interface, 0);
    target.name = match selected {
        Model::Nova if !interface.product.trim().is_empty() => interface.product.clone(),
        Model::Nova => "GameSir Nova".into(),
        Model::Cyclone2 => "GameSir Cyclone 2".into(),
    };
    target.family = DeviceFamily::Gamepad;
    target.verified_identity = true;
    target
}

fn read_with(
    target: &Target,
    mut exchange: impl FnMut(Model, &[u8], u8, u32) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let selected = model(&target.interface).ok_or_else(|| {
        crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string()
    })?;
    let (request, input_id): (&[u8], u8) = match selected {
        Model::Nova => (&nova_request(), 0),
        Model::Cyclone2 => (&cyclone_request(), 0x12),
    };
    let reply = exchange(selected, request, input_id, READ_TIMEOUT_MS).ok_or_else(|| {
        crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string()
    })?;
    let battery = match selected {
        Model::Nova => nova_battery(&reply),
        Model::Cyclone2 => cyclone_battery(&reply),
    }
    .ok_or_else(|| crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string())?;
    Ok(Snapshot::fresh(target.clone(), battery))
}

impl DeviceBackend for GameSir {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(api, interfaces)
            .into_iter()
            .map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, target: &Target) -> Result<Snapshot, String> {
        let interface = &target.interface;
        if target.backend != BackendId::GameSir || !proven(api, interface) {
            return Err(crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into());
        }
        let lock = channel::lock(&channel::collection_group(interface));
        let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut device = HidDevice::open(interface)?;
        read_with(target, |selected, request, input_id, timeout| {
            let response =
                device.transact_with_input_report(
                    request,
                    input_id,
                    timeout,
                    |reply| match selected {
                        Model::Nova => nova_battery(reply).is_some(),
                        Model::Cyclone2 => cyclone_battery(reply).is_some(),
                    },
                );
            response
        })
    }
}
