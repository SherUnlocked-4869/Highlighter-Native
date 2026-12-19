//! F87ProV2 HFD receiver status page, isolated from shared-ID SONiX keyboards.
//! Protocol evidence: MyFinder aa0228a F87ProV2 capture and AULA HFD SDK.
use super::*;
use crate::hid::HidDevice;

pub struct AulaHfd;

const PRODUCT: &str = "AULA F87ProV2D Dongle";
const REPORT_BYTES: u16 = 33;
const PAYLOAD_BYTES: usize = 32;
const TIMEOUT_MS: u32 = 1_000;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x0c45 && i.product_id == 0xfefe && i.usage_page == 0xff60 && i.usage == 0x0061
}

fn control(i: &HidInterface) -> bool {
    if !management(i)
        || i.product != PRODUCT
        || i.input_len != REPORT_BYTES
        || i.output_len != REPORT_BYTES
    {
        return false;
    }
    let path = i.path.to_ascii_lowercase();
    path.split('#')
        .nth(1)
        .is_some_and(|hardware| hardware.split('&').any(|field| field == "mi_03"))
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    channel::unique_controls(interfaces, control, management, channel::collection_group)
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    control(i)
        && descriptor::Descriptor::open(api, i)
            .is_some_and(|d| d.only_reports(i, 0, REPORT_BYTES, 0, REPORT_BYTES))
}

fn target(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::AulaHfd, i, 0);
    t.name = "AULA F87ProV2".into();
    t.family = DeviceFamily::Keyboard;
    t
}

fn request() -> [u8; REPORT_BYTES as usize] {
    let mut r = [0; REPORT_BYTES as usize];
    // Unnumbered 32-byte payload plus Windows' zero Report ID slot.
    r[..5].copy_from_slice(&[0, 0xaa, 0x10, 0x18, 0]);
    r
}

fn percent(r: &[u8]) -> Option<u8> {
    if r.len() != PAYLOAD_BYTES || r[..5] != [0x55, 0x10, 0x18, 0, 0] || r[25] > 100 {
        return None;
    }
    // The official app also polls page 0x18. Compare both address bytes so its
    // delayed reply cannot be mistaken for this page's battery reading.
    Some(r[25])
}

fn read_with(
    t: &Target,
    exchange: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    if t.backend != BackendId::AulaHfd || !control(&t.interface) {
        return Err(UNAVAILABLE.into());
    }
    let response = exchange(&request()).ok_or(UNAVAILABLE)?;
    let value = percent(&response).ok_or(UNAVAILABLE)?;
    let mut target = target(&t.interface);
    target.verified_identity = true;
    Ok(Snapshot::fresh(target, Battery::reported(value)))
}

impl DeviceBackend for AulaHfd {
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
        if t.backend != BackendId::AulaHfd || !proven(api, i) {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&channel::collection_group(i));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut device = HidDevice::open(i)?;
        read_with(t, |request| {
            let mut remaining = 32;
            let response = device.transact_with_input_report(request, 0, TIMEOUT_MS, |r| {
                remaining -= 1;
                percent(r).is_some() || remaining == 0
            });
            // Wait for the next poll after failure. The transport does not
            // distinguish a silent accepted output from a failed write.
            response
        })
    }
}
