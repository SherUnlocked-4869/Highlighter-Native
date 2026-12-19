//! Serialize a complete protocol operation on one physical HID channel.
use super::{HidApi, HidInterface, Target};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, OnceLock},
};

pub fn lock(key: &str) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<BTreeMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    let mut locks = LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    locks.entry(key.to_ascii_lowercase()).or_default().clone()
}

/// Preserve the USB interface and Windows instance while joining sibling HID collections.
pub fn collection_group(interface: &crate::hid::HidInterface) -> String {
    let path = interface.path.to_ascii_lowercase();
    let mut parts: Vec<String> = path.split('#').map(str::to_string).collect();
    if parts.len() < 4 {
        return path;
    }
    let collection = parts[1]
        .split('&')
        .find_map(|p| p.strip_prefix("col"))
        .filter(|s| s.len() == 2 && s.bytes().all(|b| b.is_ascii_hexdigit()));
    if let Some(collection) = collection {
        // Windows HID PDO 实例后缀从 &0000 起编址（即 col09 -> &0008），同时兼容测试用例的同号后缀。
        let one_based = format!("&00{collection}");
        let zero_based = u8::from_str_radix(collection, 16)
            .ok()
            .filter(|&index| index > 0)
            .map(|index| format!("&{:04x}", index - 1));
        let suffix_len = if parts[2].ends_with(&one_based) {
            Some(one_based.len())
        } else {
            zero_based
                .as_ref()
                .filter(|suffix| parts[2].ends_with(suffix.as_str()))
                .map(String::len)
        };
        if let Some(suffix_len) = suffix_len {
            let length = parts[2].len() - suffix_len;
            parts[2].truncate(length);
        }
        parts[1] = parts[1]
            .split('&')
            .filter(|p| !p.starts_with("col"))
            .collect::<Vec<_>>()
            .join("&");
    }
    parts.join("#")
}

/// The eligible control interface must be the only management collection
/// on its receiver. Individual protocols determine how to group siblings.
pub(super) fn unique_controls<K: PartialEq>(
    interfaces: &[HidInterface],
    control: impl Fn(&HidInterface) -> bool,
    management: impl Fn(&HidInterface) -> bool,
    group: impl Fn(&HidInterface) -> K,
) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|i| {
            if !control(i) {
                return false;
            }
            let key = group(i);
            interfaces
                .iter()
                .filter(|other| management(other) && group(other) == key)
                .take(2)
                .count()
                == 1
        })
        .collect()
}

pub(super) fn discover(
    api: &HidApi,
    interfaces: Vec<&HidInterface>,
    proven: impl Fn(&HidApi, &HidInterface) -> bool,
    target: impl Fn(&HidInterface) -> Target,
) -> Vec<Target> {
    interfaces
        .into_iter()
        .filter(|i| proven(api, i))
        .map(target)
        .collect()
}

/// Walk only the eight nearest ancestors. Each device still validates the
/// instance string before traversal and matches its own physical parent.
pub(super) fn usb_parent(instance: &str, matches: impl Fn(&str) -> bool) -> Option<String> {
    use winapi::um::cfgmgr32::{CM_Get_Device_IDW, CM_Get_Parent, CM_Locate_DevNodeW};
    let mut instance = crate::win32::to_wide(instance);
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
        let length = buffer.iter().position(|c| *c == 0)?;
        let name = String::from_utf16(&buffer[..length])
            .ok()?
            .to_ascii_lowercase();
        if matches(&name) {
            return Some(name);
        }
        node = parent;
    }
    None
}
