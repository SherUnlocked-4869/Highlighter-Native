//! Serialize a complete protocol operation on one physical HID channel.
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
