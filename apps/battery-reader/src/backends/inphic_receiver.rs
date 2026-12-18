//! 1EA7:0064 的 B5 控制端点电量查询；协议依据见 docs/PROTOCOLS.md。
use super::*;
use crate::hid::HidDevice;
use std::time::Instant;

pub struct InphicReceiver;
const REPORT: u8 = 0xb5;
const LENGTH: u16 = 8;
const REQUEST: [u8; 8] = [REPORT, 1, 0, 0, 0, 0, 0, 0];
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn control(i: &HidInterface) -> bool {
    i.vendor_id == 0x1ea7
        && i.product_id == 0x0064
        && i.usage_page == 0xffb5
        && i.usage == 1
        && i.input_len == LENGTH
        && i.output_len == LENGTH
        && i.feature_len == 0
        && i.path
            .to_ascii_lowercase()
            .split('#')
            .nth(1)
            .is_some_and(|part| part.split('&').any(|field| field == "col01"))
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    control(i)
        && descriptor::Descriptor::open(api, i)
            .is_some_and(|d| d.only_input_output_report(i, REPORT, LENGTH))
}

fn discover_with(
    interfaces: &[HidInterface],
    proof: impl Fn(&HidInterface) -> bool,
) -> Vec<Target> {
    interfaces
        .iter()
        .filter(|i| {
            control(i)
                && interfaces
                    .iter()
                    .filter(|other| {
                        control(other)
                            && channel::collection_group(i) == channel::collection_group(other)
                    })
                    .count()
                    == 1
        })
        .filter(|i| proof(i))
        .map(|i| {
            let mut target = Target::new(BackendId::InphicReceiver, i, 0);
            target.name = "Inphic 2.4G Mouse".into();
            target.family = DeviceFamily::Mouse;
            target
        })
        .collect()
}

fn battery(frame: &[u8]) -> Option<Battery> {
    if frame.len() != usize::from(LENGTH) || frame[..3] != [REPORT, 1, 1] || frame[3] > 100 {
        return None;
    }
    Some(Battery {
        percent: Some(frame[3]),
        charging: None,
        estimated_percent: None,
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

fn read_with(
    target: &Target,
    mut exchange: impl FnMut(&[u8]) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    if target.backend != BackendId::InphicReceiver || target.address != 0 || !control(target.hid()?)
    {
        return Err(UNAVAILABLE.into());
    }
    let response = exchange(&REQUEST).ok_or(UNAVAILABLE)?;
    let battery = battery(&response).ok_or(UNAVAILABLE)?;
    Ok(Snapshot {
        target: target.clone(),
        battery: Some(battery),
        battery_at: Some(Instant::now()),
        connected: true,
        battery_unavailable: false,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

impl DeviceBackend for InphicReceiver {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(discover_with(interfaces, |i| proven(api, i)))
    }

    fn read(&self, api: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        let i = target.hid()?;
        let lock = channel::lock(&channel::collection_group(i));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        if target.backend != BackendId::InphicReceiver || target.address != 0 || !proven(api, i) {
            return Err(UNAVAILABLE.into());
        }
        let mut device = HidDevice::open(i)?;
        read_with(target, |packet| {
            let started = Instant::now();
            let response = device
                .transact_control_output_armed(packet, 2500, |frame| battery(frame).is_some());
            trace::record(
                i,
                target.backend,
                "query-battery",
                0,
                REPORT,
                packet.len(),
                response.as_ref().map_or(0, Vec::len),
                started,
                if response.is_some() {
                    trace::Outcome::Ok
                } else {
                    trace::Outcome::NoReply
                },
            );
            response
        })
    }
}
