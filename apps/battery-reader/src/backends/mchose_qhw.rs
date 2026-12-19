//! MCHOSE G98 V3 battery-only QHW command. See docs/PROTOCOLS.md for evidence.
use super::*;
use crate::hid::HidDevice;
use std::sync::atomic::{AtomicU8, Ordering};

pub struct MchoseQhw;
static SEQUENCE: AtomicU8 = AtomicU8::new(0);

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x3837 && i.product_id == 0x1015 && i.usage_page == 0xff80 && i.usage == 1
}

fn control(i: &HidInterface) -> bool {
    management(i)
        && i.product == "MCHOSE G98 V3 2.4G"
        && (11..=4096).contains(&i.input_len)
        && (9..=4096).contains(&i.output_len)
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    channel::unique_controls(interfaces, control, management, channel::collection_group)
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    control(i)
        && descriptor::Descriptor::open(api, i).is_some_and(|caps| {
            caps.only_input_output_report_lengths(i, 0x4d, i.input_len, i.output_len)
        })
}

fn request(sequence: u8, output_len: u16) -> Vec<u8> {
    let mut frame = vec![0; usize::from(output_len)];
    frame[..9].copy_from_slice(&[0x4d, 1, 3, 0, 4, 9, 0, sequence, 0x0e ^ sequence]);
    frame
}

fn battery(reply: &[u8], sequence: u8, input_len: u16) -> Option<Battery> {
    if reply.len() != usize::from(input_len)
        || reply.len() < 11
        || reply[..8] != [0x4d, 1, 3, 2, 4, 9, 0, sequence]
        || reply[9] > 100
    {
        return None;
    }
    let charging = match reply[8] {
        0 | 2 => false,
        1 => true,
        _ => return None,
    };
    // The official parser extracts, but does not validate, the reply checkCode.
    // Do not assume the output XOR also describes incoming firmware reports.
    Some(Battery::reading(Some(reply[9]), Some(charging)))
}

fn read_with(
    target: &Target,
    sequence: u8,
    mut exchange: impl FnMut(&[u8]) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let i = &target.interface;
    let fail = || crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string();
    if !control(i) {
        return Err(fail());
    }
    let reply = exchange(&request(sequence, i.output_len)).ok_or_else(fail)?;
    let battery = battery(&reply, sequence, i.input_len).ok_or_else(fail)?;
    Ok(Snapshot::fresh(target.clone(), battery))
}

impl DeviceBackend for MchoseQhw {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(interfaces)
            .into_iter()
            .filter(|i| proven(api, i))
            .map(|i| {
                let mut target = Target::new(BackendId::MchoseQhw, i, 0);
                target.name = "MCHOSE G98 V3".into();
                target.family = DeviceFamily::Keyboard;
                target
            })
            .collect())
    }

    fn read(&self, api: &HidApi, target: &Target) -> Result<Snapshot, String> {
        let interface = &target.interface;
        if !proven(api, interface) {
            return Err(crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").into());
        }
        let lock = channel::lock(&channel::collection_group(interface));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut device = HidDevice::open(interface)?;
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        read_with(target, sequence, |request| {
            device.transact(request, 1_500, |r| {
                battery(r, sequence, interface.input_len).is_some()
            })
        })
    }
}
