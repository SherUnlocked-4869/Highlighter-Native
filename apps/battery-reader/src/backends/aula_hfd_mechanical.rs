//! Exact AULA mechanical receivers using the official 56-byte HFD info reader.
//! Other shared-ID models and auxiliary channels are not protocol fallbacks.
use super::*;
use crate::hid::HidDevice;
use std::time::{Duration, Instant};

pub struct AulaHfdMechanical;

const INFO_BYTES: usize = 56;
const TRANSACTION_LIMIT: Duration = Duration::from_secs(2);
const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";

#[derive(Clone, Copy)]
struct Model {
    product: &'static str,
    name: &'static str,
    page: u16,
    usage: u16,
    firmware: &'static [u16],
}

const MODELS: &[Model] = &[
    Model {
        product: "AULA F108ProV2C Dongle",
        name: "AULA F108 Pro V2C",
        page: 0xff68,
        usage: 0x61,
        firmware: &[0x273a, 0x2749],
    },
    Model {
        product: "AULA F87ProV2C Dongle",
        name: "AULA F87 Pro V2C",
        page: 0xff68,
        usage: 0x61,
        firmware: &[0x2712, 0x2738, 0x2747],
    },
    Model {
        product: "AULA NOVA98 Dongle",
        name: "AULA NOVA98",
        page: 0xff80,
        usage: 0x71,
        firmware: &[0x273b, 0x275d],
    },
];

fn model(i: &HidInterface) -> Option<&'static Model> {
    if i.vendor_id != 0x0c45 || i.product_id != 0xfefc {
        return None;
    }
    MODELS
        .iter()
        .find(|m| i.product == m.product && i.usage_page == m.page && i.usage == m.usage)
}

fn management(i: &HidInterface) -> bool {
    i.vendor_id == 0x0c45
        && i.product_id == 0xfefc
        && MODELS
            .iter()
            .any(|m| i.usage_page == m.page && i.usage == m.usage)
}

fn hidden_management(skipped: &[crate::hid::Skipped]) -> bool {
    skipped.iter().any(|entry| {
        let path = entry.path.to_ascii_lowercase();
        path.split('#').nth(1).is_some_and(|hardware| {
            let fields: Vec<_> = hardware.split('&').collect();
            fields.contains(&"vid_0c45") && fields.contains(&"pid_fefc")
        })
    })
}

fn device_instance(i: &HidInterface) -> Option<String> {
    parent_control::instance(i, management, |fields| {
        parent_control::standard_fields(fields, "vid_0c45", "pid_fefc")
    })
}

fn physical_parent(name: &str) -> bool {
    parent_control::physical_parent(name, "vid_0c45", "pid_fefc")
}

fn usb_parent(i: &HidInterface) -> Option<String> {
    channel::usb_parent(&device_instance(i)?, physical_parent)
}

fn control(i: &HidInterface) -> bool {
    model(i).is_some()
        && matches!(i.input_len, 33 | 65)
        && i.output_len == i.input_len
        && device_instance(i).is_some()
}

fn proven(api: &HidApi, i: &HidInterface) -> bool {
    control(i)
        && descriptor::Descriptor::open(api, i).is_some_and(|d| {
            d.single_input_output_byte_report_ids(i, i.input_len, i.output_len) == Some((0, 0))
        })
}

fn select_with(
    interfaces: &[HidInterface],
    parent: impl FnMut(&HidInterface) -> Option<String>,
    mut proof: impl FnMut(&HidInterface) -> bool,
) -> Vec<(&HidInterface, String)> {
    parent_control::select(
        interfaces,
        management,
        parent,
        physical_parent,
        |i, parent| (control(i) && proof(i)).then_some((i, parent)),
    )
}

// Callers hold the actual USB parent lock while refreshing this selection and
// proving its descriptor. Other receivers' descriptors are not opened here.
fn current<'a>(
    api: &HidApi,
    interfaces: &'a [HidInterface],
    original: &HidInterface,
    parent: &str,
) -> Option<&'a HidInterface> {
    let candidates = select_with(interfaces, usb_parent, |_| true);
    let (i, _) = candidates.into_iter().find(|(i, current_parent)| {
        i.path.eq_ignore_ascii_case(&original.path)
            && current_parent.as_str() == parent
            && i.product == original.product
    })?;
    proven(api, i).then_some(i)
}

fn target(i: &HidInterface) -> Target {
    let mut t = Target::new(BackendId::AulaHfdMechanical, i, 0);
    if let Some(model) = model(i) {
        t.name = model.name.into();
    }
    t.family = DeviceFamily::Keyboard;
    t
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Page {
    offset: u8,
    length: u8,
    last: bool,
}

fn pages(report_bytes: u16) -> Option<Vec<Page>> {
    let capacity = match report_bytes {
        33 => 24usize,
        65 => 56,
        _ => return None,
    };
    Some(
        (0..INFO_BYTES)
            .step_by(capacity)
            .map(|offset| {
                let length = (INFO_BYTES - offset).min(capacity);
                Page {
                    offset: offset as u8,
                    length: length as u8,
                    last: offset + length == INFO_BYTES,
                }
            })
            .collect(),
    )
}

fn request(report_bytes: u16, page: Page) -> Option<Vec<u8>> {
    if !pages(report_bytes)?.contains(&page) {
        return None;
    }
    let mut frame = vec![0; usize::from(report_bytes)];
    frame[..9].copy_from_slice(&[
        0,
        0xaa,
        0x10,
        page.length,
        page.offset,
        0,
        0,
        u8::from(page.last),
        0,
    ]);
    Some(frame)
}

fn response(frame: &[u8], report_bytes: u16, page: Page) -> Option<&[u8]> {
    if !pages(report_bytes)?.contains(&page)
        || frame.len() != usize::from(report_bytes - 1)
        || frame[..2] != [0x55, 0x10]
        || frame[3..5] != [page.offset, 0]
    {
        return None;
    }
    // The SDK calls byte2 lenOrType and does not establish reply-tail flags or
    // checksum. Match command/address and require the complete requested data.
    frame.get(8..8 + usize::from(page.length))
}

fn identity(head: &[u8], model: &Model) -> bool {
    if head.len() < 19 {
        return false;
    }
    u16::from_le_bytes([head[4], head[5]]) == 0x38a6
        && model
            .firmware
            .contains(&u16::from_le_bytes([head[6], head[7]]))
        && (1..=100).contains(&head[17])
}

fn read_with(
    t: &Target,
    mut exchange: impl FnMut(Page, &[u8]) -> Option<Vec<u8>>,
) -> Result<Snapshot, String> {
    let i = &t.interface;
    if t.backend != BackendId::AulaHfdMechanical || !control(i) {
        return Err(UNAVAILABLE.into());
    }
    let model = model(i).ok_or(UNAVAILABLE)?;
    let mut data = Vec::with_capacity(INFO_BYTES);
    let mut measured = None;
    for page in pages(i.output_len).ok_or(UNAVAILABLE)? {
        let request = request(i.output_len, page).ok_or(UNAVAILABLE)?;
        let frame = exchange(page, &request).ok_or(UNAVAILABLE)?;
        let part = response(&frame, i.input_len, page).ok_or(UNAVAILABLE)?;
        if page.offset == 0 {
            // A foreign model or unavailable battery must stop
            // before any subsequent GET_INFO page is sent.
            if !identity(part, model) {
                return Err(UNAVAILABLE.into());
            }
            measured = Some(Instant::now());
        }
        data.extend_from_slice(part);
    }
    if data.len() != INFO_BYTES || !identity(&data, model) {
        return Err(UNAVAILABLE.into());
    }
    let mut target = target(i);
    target.verified_identity = true;
    Ok(Snapshot {
        target,
        battery: Some(Battery::reported(data[17])),
        battery_at: measured,
        battery_unavailable: false,
        connected: true,
    })
}

impl DeviceBackend for AulaHfdMechanical {
    fn discover(&self, api: &HidApi, _: &[HidInterface]) -> Result<Vec<Target>, String> {
        let report = crate::hid::enumerate_all_report(api)?;
        if hidden_management(&report.skipped) {
            return Ok(Vec::new());
        }
        let candidates = select_with(&report.interfaces, usb_parent, |_| true);
        let mut targets = Vec::new();
        for (original, parent) in candidates {
            let lock = channel::lock(&parent);
            let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
            let fresh = crate::hid::enumerate_all_report(api)?;
            if hidden_management(&fresh.skipped) {
                continue;
            }
            if let Some(i) = current(api, &fresh.interfaces, original, &parent) {
                targets.push(target(i));
            }
        }
        Ok(targets)
    }

    fn read(&self, api: &HidApi, t: &Target) -> Result<Snapshot, String> {
        if t.backend != BackendId::AulaHfdMechanical || !control(&t.interface) {
            return Err(UNAVAILABLE.into());
        }
        let original = &t.interface;
        let parent = usb_parent(original).ok_or(UNAVAILABLE)?;
        let lock = channel::lock(&parent);
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        // Re-enumerate after taking the physical receiver lock. A skipped
        // same-ID interface can hide a second management collection.
        let report = crate::hid::enumerate_all_report(api)?;
        if hidden_management(&report.skipped) {
            return Err(UNAVAILABLE.into());
        }
        let i = current(api, &report.interfaces, original, &parent).ok_or(UNAVAILABLE)?;
        model(i).ok_or(UNAVAILABLE)?;
        let mut device = HidDevice::open(i)?;
        let transaction = Instant::now();
        read_with(&target(i), |page, request| {
            let left = TRANSACTION_LIMIT.checked_sub(transaction.elapsed())?;
            let timeout = left.as_millis().min(600) as u32;
            if timeout == 0 {
                return None;
            }
            let mut remaining = 32;
            device.transact_with_input_report(request, 0, timeout, |frame| {
                remaining -= 1;
                (frame.len() >= 5 && frame[..2] == [0x55, 0x10] && frame[3..5] == [page.offset, 0])
                    || remaining == 0
            })
        })
    }
}
