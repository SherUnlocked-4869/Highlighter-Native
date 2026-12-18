//! One process, one topology. Neither paths nor USB serials leave this process.
use crate::hid::{EnumerateReport, HidInterface};
use std::sync::OnceLock;

#[repr(C)]
struct Descriptor {
    node: u32,
    group: u32,
    vid: u16,
    pid: u16,
    page: u16,
    usage: u16,
    input: u16,
    output: u16,
    feature: u16,
    restriction: u16,
    path: [u16; 512],
    product: [u16; 64],
    serial: [u16; 64],
}

#[repr(C)]
struct Reading {
    name: [u16; 64],
    kind: i32,
    level: i32,
    estimated: i32,
}

extern "C" {
    fn battery_scan(complete: *mut i32) -> usize;
    fn battery_descriptor(index: usize, dest: *mut Descriptor);
    fn battery_container(node: u32, id: *mut u8) -> i32;
    fn battery_query(index: usize, mode: i32, dest: *mut Reading) -> usize;
}

pub struct Entry {
    pub index: usize,
    pub group: u32,
    pub node: u32,
    pub restricted: bool,
    pub interface: HidInterface,
}

pub struct Catalog {
    pub entries: Vec<Entry>,
    pub complete: bool,
}

fn string(value: &[u16]) -> String {
    String::from_utf16_lossy(value.split(|&v| v == 0).next().unwrap_or_default())
}

pub fn get() -> &'static Catalog {
    static SCAN: OnceLock<Catalog> = OnceLock::new();
    SCAN.get_or_init(|| {
        let mut complete = 0;
        // The C storage is initialized here and read-only after publication.
        let count = unsafe { battery_scan(&mut complete) };
        let mut entries = Vec::with_capacity(count);
        for index in 0..count {
            // repr(C) integer fields and arrays all have a valid zero representation.
            let mut d: Descriptor = unsafe { std::mem::zeroed() };
            unsafe { battery_descriptor(index, &mut d) };
            if d.vid == 0 || d.restriction == 2 || d.path[0] == 0 {
                continue;
            }
            let product = string(&d.product).trim().to_owned();
            // The dock shares its PID with a wireless receiver. It has no
            // battery status and generic family queries can block until exit.
            if (d.vid, d.pid) == (0x3837, 0x1012) && product.eq_ignore_ascii_case("MCHOSE MagDock") {
                continue;
            }
            entries.push(Entry {
                index,
                group: d.group,
                node: d.node,
                restricted: d.restriction != 0,
                interface: HidInterface {
                    path: string(&d.path),
                    vendor_id: d.vid,
                    product_id: d.pid,
                    usage_page: d.page,
                    usage: d.usage,
                    input_len: d.input,
                    output_len: d.output,
                    feature_len: d.feature,
                    product,
                    serial: string(&d.serial).trim().to_owned(),
                },
            });
        }
        Catalog {
            entries,
            complete: complete != 0,
        }
    })
}

pub fn report(mut devnode: impl FnMut(&str, u32)) -> Result<EnumerateReport, String> {
    let mut interfaces = Vec::new();
    for e in &get().entries {
        if !e.restricted {
            devnode(&e.interface.path, e.node);
            interfaces.push(e.interface.clone());
        }
    }
    Ok(EnumerateReport {
        interfaces,
        skipped: Vec::new(),
    })
}

pub fn container(node: u32) -> Option<[u8; 16]> {
    let mut id = [0; 16];
    (unsafe { battery_container(node, id.as_mut_ptr()) } != 0
        && id != [0; 16]
        && !(id[..8] == [0; 8] && id[8..] == [255; 8]))
        .then_some(id)
}

#[derive(Clone, Copy)]
#[repr(i32)]
pub enum Query {
    Exact,
    Family,
    HidPlus,
    Misiom,
    Standard,
}

pub fn query(index: usize, route: Query, fallback: &str) -> Vec<crate::Device> {
    let mut rows: [Reading; 8] = unsafe { std::mem::zeroed() };
    // The C bridge writes at most eight bounded records and retains no pointers.
    let n = unsafe { battery_query(index, route as i32, rows.as_mut_ptr()) };
    rows.iter()
        .take(n)
        .filter_map(|r| {
            if !(0..=100).contains(&r.level) {
                return None;
            }
            let name = string(&r.name);
            Some(crate::Device {
                name: if name.trim().is_empty() {
                    fallback.to_owned()
                } else {
                    name
                },
                kind: match r.kind {
                    1 => "mouse",
                    2 => "keyboard",
                    3 | 4 => "audio",
                    5 => "pad",
                    6 => "pen",
                    7 => "speaker",
                    _ => "other",
                },
                level: r.level as u8,
                estimated: r.estimated != 0,
            })
        })
        .collect()
}
