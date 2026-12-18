//! Veekos Shine 60 2.4G receiver status page; read-only Feature access.
use super::descriptor::FeatureReportProof;
use super::*;
use crate::win32::to_wide;
use std::collections::BTreeMap;
use winapi::um::cfgmgr32::{CM_Get_Device_IDW, CM_Get_Parent, CM_Locate_DevNodeW};

pub struct VeekosShine60;

const VENDOR: u16 = 0x3151;
const PRODUCT: u16 = 0x5026;
const NAME: &str = "Veekos 2.4G Wireless Keyboard";
const REPORT_BYTES: u16 = 65;

fn management(i: &HidInterface) -> bool {
    i.vendor_id == VENDOR
        && i.product_id == PRODUCT
        && i.product == NAME
        && i.usage_page == 0xffff
        && i.usage == 2
        && i.input_len == 0
        && i.output_len == 0
        && i.feature_len == REPORT_BYTES
        && i.path.to_ascii_lowercase().contains("&mi_02")
}

fn report_proof(api: &HidApi, interface: &HidInterface) -> FeatureReportProof {
    if !management(interface) {
        return FeatureReportProof::Unknown;
    }
    let Some(descriptor) = descriptor::Descriptor::open(api, interface) else {
        return FeatureReportProof::Unknown;
    };
    descriptor.single_feature_report(interface, REPORT_BYTES, &[0x83, 0])
}

fn device_instance(interface: &HidInterface) -> Option<String> {
    if !management(interface) {
        return None;
    }
    let path = interface.path.to_ascii_lowercase();
    let parts: Vec<_> = path.split('#').collect();
    if parts.len() != 4
        || parts[0] != r"\\?\hid"
        || parts[2].is_empty()
        || parts[3].is_empty()
        || path.contains('\0')
        || parts[1].contains('\\')
        || parts[2].contains('\\')
    {
        return None;
    }
    let fields: Vec<_> = parts[1].split('&').collect();
    for required in ["vid_3151", "pid_5026", "mi_02"] {
        if fields.iter().filter(|field| **field == required).count() != 1 {
            return None;
        }
    }
    for prefix in ["vid_", "pid_", "mi_"] {
        if fields
            .iter()
            .filter(|field| field.starts_with(prefix))
            .count()
            != 1
        {
            return None;
        }
    }
    let collections: Vec<_> = fields
        .iter()
        .filter_map(|field| field.strip_prefix("col"))
        .collect();
    if collections.len() > 1
        || collections
            .iter()
            .any(|index| index.len() != 2 || !index.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return None;
    }
    Some(format!("hid\\{}\\{}", parts[1], parts[2]))
}

fn physical_parent(name: &str) -> bool {
    let parts: Vec<_> = name.split('\\').collect();
    if parts.len() != 3 || parts[0] != "usb" || parts[2].is_empty() || name.contains('\0') {
        return false;
    }
    let fields: Vec<_> = parts[1].split('&').collect();
    fields.len() == 2 && fields.contains(&"vid_3151") && fields.contains(&"pid_5026")
}

fn usb_parent(interface: &HidInterface) -> Option<String> {
    let mut instance = to_wide(&device_instance(interface)?);
    let mut node = 0;
    if unsafe { CM_Locate_DevNodeW(&mut node, instance.as_mut_ptr(), 0) } != 0 {
        return None;
    }
    for _ in 0..8 {
        let mut parent = 0;
        if unsafe { CM_Get_Parent(&mut parent, node, 0) } != 0 {
            return None;
        }
        let mut buffer = [0u16; 512];
        if unsafe { CM_Get_Device_IDW(parent, buffer.as_mut_ptr(), buffer.len() as u32, 0) } != 0 {
            return None;
        }
        let length = buffer.iter().position(|unit| *unit == 0)?;
        let name = String::from_utf16(&buffer[..length])
            .ok()?
            .to_ascii_lowercase();
        if physical_parent(&name) {
            return Some(name);
        }
        node = parent;
    }
    None
}

fn select_with(
    interfaces: &[HidInterface],
    mut parent: impl FnMut(&HidInterface) -> Option<String>,
    mut proof: impl FnMut(&HidInterface) -> FeatureReportProof,
) -> Vec<(&HidInterface, u8)> {
    let mut groups: BTreeMap<String, Vec<&HidInterface>> = BTreeMap::new();
    for interface in interfaces.iter().filter(|interface| management(interface)) {
        if device_instance(interface).is_none() {
            return Vec::new();
        }
        let Some(key) = parent(interface)
            .map(|key| key.to_ascii_lowercase())
            .filter(|key| physical_parent(key))
        else {
            return Vec::new();
        };
        groups.entry(key).or_default().push(interface);
    }
    let mut selected = Vec::new();
    'groups: for members in groups.into_values() {
        let mut candidate = None;
        for interface in members {
            match proof(interface) {
                FeatureReportProof::Match(report_id) => {
                    if candidate.is_some() {
                        continue 'groups;
                    }
                    candidate = Some((interface, report_id));
                }
                FeatureReportProof::Mismatch => {}
                FeatureReportProof::Unknown => continue 'groups,
            }
        }
        if let Some(candidate) = candidate {
            selected.push(candidate);
        }
    }
    selected
}

fn target(interface: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::VeekosShine60, interface, 0);
    target.name = "Veekos Shine 60".into();
    target.family = DeviceFamily::Keyboard;
    target.key = crate::device::stable_key(&format!(
        "veekos-shine60:{}:{}",
        interface.serial.trim(),
        interface.path
    ));
    target.verified_identity = true;
    target
}

fn candidates(api: &HidApi, interfaces: &[HidInterface]) -> Vec<(Target, u8)> {
    select_with(interfaces, usb_parent, |interface| {
        report_proof(api, interface)
    })
    .into_iter()
    .map(|(interface, report_id)| (target(interface), report_id))
    .collect()
}

fn decode(frame: &[u8], id: u8) -> Option<u8> {
    if frame.len() != usize::from(REPORT_BYTES) {
        return None;
    }
    (frame[0] == id && frame[1] == 0 && frame[2] <= 100 && frame[3] == 100).then_some(frame[2])
}

fn snapshot(target: &Target, level: u8) -> Snapshot {
    Snapshot {
        target: target.clone(),
        battery: Some(Battery {
            percent: Some(level),
            estimated_percent: None,
            charging: None,
            voltage_mv: None,
            approximate: false,
            level: None,
        }),
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
        connected: true,
        battery_at: Some(std::time::Instant::now()),
        battery_unavailable: false,
    }
}

fn read_value(api: &HidApi, original: &Target) -> Result<Snapshot, String> {
    let interfaces = crate::hid::enumerate_all_report(api)?.interfaces;
    let (target, id) = candidates(api, &interfaces)
        .into_iter()
        .find(|(target, _)| {
            original.hid().is_ok_and(|source| {
                target
                    .hid()
                    .is_ok_and(|candidate| source.path.eq_ignore_ascii_case(&candidate.path))
            })
        })
        .ok_or_else(|| "Shine 60 状态通道未确认".to_string())?;
    if target.key != original.key {
        return Err("Shine 60 身份已变化".into());
    }
    let interface = target
        .hid()
        .map_err(|_| "Shine 60 状态通道无效".to_string())?;
    let frame = crate::hid::query_report(interface, id, true, 800)
        .ok_or_else(|| "Shine 60 无有效 Feature 回复".to_string())?;
    let level = decode(&frame, id).ok_or_else(|| "Shine 60 状态回复无效".to_string())?;
    Ok(snapshot(&target, level))
}

impl DeviceBackend for VeekosShine60 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        Ok(candidates(api, interfaces)
            .into_iter()
            .map(|(target, _)| target)
            .collect())
    }

    fn read(&self, api: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        if target.backend != BackendId::VeekosShine60 {
            return Err("Shine 60 目标无效".into());
        }
        read_value(api, target)
    }
}
