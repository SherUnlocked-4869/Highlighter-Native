//! Magic Trackpad 2 battery collection preserved by mac-precision-touchpad.
//! Its Settings sample reads Input 90 on 05AC:0265 / FF00:0014, three bytes.
//! No touch, actuator or PTP configuration interface is opened.
use super::*;
use std::time::Instant;

pub struct AppleTrackpad;
const REPORT: u8 = 0x90;
const LENGTH: u16 = 3;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn control(i: &HidInterface) -> bool {
    i.vendor_id == 0x05ac
        && i.product_id == 0x0265
        && i.usage_page == 0xff00
        && i.usage == 0x14
        && i.input_len == LENGTH
        && i.output_len == 0
        && i.feature_len == 0
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    control(i)
        && descriptor::Descriptor::open(api, i)
            .is_some_and(|d| d.input_report_ids(i, LENGTH, &[REPORT]))
}

fn target(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::AppleTrackpad, i, 0);
    t.name = "Apple Magic Trackpad 2".into();
    t.family = DeviceFamily::Unknown;
    t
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
        .map(target)
        .collect()
}

fn battery(r: &[u8]) -> Option<Battery> {
    if r.len() != usize::from(LENGTH) || r[0] != REPORT || r[2] > 100 {
        return None;
    }
    // The upstream sample exposes BatteryFlags but does not document their meaning.
    Some(Battery {
        percent: Some(r[2]),
        charging: None,
        estimated_percent: None,
        voltage_mv: None,
        approximate: false,
        level: None,
    })
}

fn read_with(
    t: &Target,
    read: impl FnOnce(u8, u32) -> Result<Vec<u8>, String>,
) -> Result<Snapshot, String> {
    if t.backend != BackendId::AppleTrackpad
        || t.address != 0
        || !control(t.hid()?)
        || t.key != target(t.hid()?).key
    {
        return Err(UNAVAILABLE.into());
    }
    let response = read(REPORT, 500)?;
    let battery = battery(&response).ok_or(UNAVAILABLE)?;
    let mut verified = target(t.hid()?);
    verified.verified_identity = true;
    Ok(Snapshot {
        target: verified,
        battery: Some(battery),
        battery_at: Some(Instant::now()),
        connected: true,
        battery_unavailable: false,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

impl DeviceBackend for AppleTrackpad {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(discover_with(interfaces, |i| proven(api, i)))
    }

    fn read(&self, api: &HidApi, t: &Target, _: bool) -> Result<Snapshot, String> {
        let i = t.hid()?;
        if t.backend != BackendId::AppleTrackpad || !proven(api, i) {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&channel::collection_group(i));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut input = feature::FeatureChannel::open_input_control(i)?;
        let started = Instant::now();
        let result = read_with(t, |report, timeout| input.receive_input(report, timeout));
        trace::record(
            i,
            BackendId::AppleTrackpad,
            "query-battery",
            u16::from(REPORT),
            REPORT,
            0,
            if result.is_ok() {
                usize::from(LENGTH)
            } else {
                0
            },
            started,
            if result.is_ok() {
                trace::Outcome::Ok
            } else {
                trace::Outcome::NoReply
            },
        );
        result
    }
}
