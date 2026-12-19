//! HID instance and USB parent checks shared by receiver-specific backends.
use super::HidInterface;
use std::collections::BTreeMap;

pub(super) fn instance(
    i: &HidInterface,
    management: impl FnOnce(&HidInterface) -> bool,
    valid: impl FnOnce(&[&str]) -> bool,
) -> Option<String> {
    if !management(i) {
        return None;
    }
    let path = i.path.to_ascii_lowercase();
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
    valid(&fields).then(|| format!("hid\\{}\\{}", parts[1], parts[2]))
}

/// Each required value must occur once and its prefix must have no other value.
pub(super) fn exact_fields(fields: &[&str], required: &[&str], prefixes: &[&str]) -> bool {
    required
        .iter()
        .all(|value| fields.iter().filter(|field| *field == value).count() == 1)
        && prefixes.iter().all(|prefix| {
            fields
                .iter()
                .filter(|field| field.starts_with(prefix))
                .count()
                == 1
        })
}

pub(super) fn standard_fields(fields: &[&str], vid: &str, pid: &str) -> bool {
    exact_fields(fields, &[vid, pid], &["vid_", "pid_"]) && valid_indices(fields)
}

fn valid_indices(fields: &[&str]) -> bool {
    for prefix in ["mi_", "col"] {
        let mut indices = fields.iter().filter_map(|field| field.strip_prefix(prefix));
        if let Some(index) = indices.next() {
            if indices.next().is_some()
                || index.len() != 2
                || !index.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return false;
            }
        }
    }
    true
}

pub(super) fn physical_parent(name: &str, vid: &str, pid: &str) -> bool {
    let parts: Vec<_> = name.split('\\').collect();
    if parts.len() != 3 || parts[0] != "usb" || parts[2].is_empty() {
        return false;
    }
    let fields: Vec<_> = parts[1].split('&').collect();
    fields.len() == 2 && fields.contains(&vid) && fields.contains(&pid)
}

/// Count all matching collections before any product or report filtering.
/// An unresolved sibling invalidates the entire selection.
pub(super) fn groups(
    interfaces: &[HidInterface],
    management: impl Fn(&HidInterface) -> bool,
    mut parent: impl FnMut(&HidInterface) -> Option<String>,
    valid_parent: impl Fn(&str) -> bool,
) -> BTreeMap<String, Vec<&HidInterface>> {
    let mut groups: BTreeMap<String, Vec<&HidInterface>> = BTreeMap::new();
    for i in interfaces.iter().filter(|i| management(i)) {
        let Some(key) = parent(i).filter(|key| valid_parent(key)) else {
            return BTreeMap::new();
        };
        groups.entry(key).or_default().push(i);
    }
    groups
}

pub(super) fn select<'a, T>(
    interfaces: &'a [HidInterface],
    management: impl Fn(&HidInterface) -> bool,
    parent: impl FnMut(&HidInterface) -> Option<String>,
    valid_parent: impl Fn(&str) -> bool,
    mut prove: impl FnMut(&'a HidInterface, String) -> Option<T>,
) -> Vec<T> {
    let mut result = Vec::new();
    for (parent, members) in groups(interfaces, management, parent, valid_parent) {
        if let [i] = members.as_slice() {
            if let Some(proven) = prove(i, parent) {
                result.push(proven);
            }
        }
    }
    result
}
