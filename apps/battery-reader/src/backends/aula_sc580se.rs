//! SC580SE (M057) device-info feature report on USB and the 2.4 GHz receiver.
use super::feature::FeatureChannel;
use super::*;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

pub struct AulaSc580Se;

const RECEIVER: u16 = 0x5b5f;
const WIRED: u16 = 0x5b5e;
const REPORT: u8 = 0x0c;
const LENGTH: u16 = 33;
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";
static SEQUENCE: AtomicU8 = AtomicU8::new(1);

fn control(i: &HidInterface) -> bool {
    i.vendor_id == 0x248d
        && matches!(
            (i.product_id, i.product.as_str()),
            (RECEIVER, "Wireless-Receiver") | (WIRED, "USB Gaming Mouse")
        )
        && (i.usage_page, i.usage) == (0xff00, 1)
        && (i.input_len, i.output_len, i.feature_len) == (0, 0, LENGTH)
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    control(i)
        && descriptor::Descriptor::open(api, i)
            .is_some_and(|d| d.feature_byte_report(i, REPORT, LENGTH))
}

fn target(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::AulaSc580Se, i, 0);
    t.family = DeviceFamily::Mouse;
    t
}

fn request(seq: u8) -> [u8; LENGTH as usize] {
    let mut p = [0; LENGTH as usize];
    p[..5].copy_from_slice(&[REPORT, 1, 0x20, 0, seq]);
    p
}

fn battery(r: &[u8], seq: u8) -> Option<Battery> {
    // An offline receiver can echo a fresh sequence and its last percentage.
    if r.len() != usize::from(LENGTH)
        || r[..8] != [REPORT, 1, 0x20, 0, seq, 1, 16, 0]
        || &r[8..12] != b"M057"
        || r[21] != 1
    {
        return None;
    }
    let (percent, charging) = match r[19] {
        0 if r[18] <= 100 => (Some(r[18]), false),
        // The driver hides the percentage while charging. Hardware returned
        // 100 here even though the active wireless reading was 87% on unplug.
        1 => (None, true),
        2 => (Some(100), false),
        _ => return None,
    };
    Some(Battery::reading(percent, Some(charging)))
}

impl DeviceBackend for AulaSc580Se {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(interfaces
            .iter()
            .filter(|i| proven(api, i))
            .map(target)
            .collect())
    }

    fn read(&self, api: &HidApi, t: &Target) -> Result<Snapshot, String> {
        let i = &t.interface;
        if t.backend != BackendId::AulaSc580Se
            || t.address != 0
            || !control(i)
            || t.key != target(i).key
        {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&channel::collection_group(i));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let scan = enumeration::scan(api)?;
        let current = scan
            .interfaces
            .iter()
            .find(|c| {
                c.path.eq_ignore_ascii_case(&i.path)
                    && c.serial == i.serial
                    && c.product_id == i.product_id
                    && proven(api, c)
            })
            .ok_or(UNAVAILABLE)?;
        let mut device = FeatureChannel::open(current)?;
        for _ in 0..2 {
            let seq = SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let packet = request(seq);
            let reply = device.send(&packet, 500).and_then(|()| {
                std::thread::sleep(Duration::from_millis(10));
                device.receive(REPORT, 500)
            });
            let bytes = reply.as_deref().unwrap_or_default();
            let reading = battery(bytes, seq);
            if let Some(battery) = reading {
                let mut target = target(current);
                target.name = "AULA SC580SE".into();
                target.verified_identity = true;
                return Ok(Snapshot::fresh(target, battery));
            }
            // The vendor retries once if the reply has no payload yet.
            if bytes.len() != packet.len() || bytes[..5] != packet[..5] || bytes[6] != 0 {
                break;
            }
        }
        Err(UNAVAILABLE.into())
    }
}
