//! Status-only endpoints, opened read-only. If a sleeping device doesn't
//! publish a valid status before the deadline, don't fabricate a reading.
use super::*;

#[derive(Clone, Copy)]
pub(super) enum Model {
    Rapoo,
    Pulse,
    Quantum,
}

pub(super) fn identify(i: &Interface, instance: &str) -> Option<Model> {
    let c = &i.caps;
    let len = c.InputReportByteLength;
    if !(5..=65).contains(&len) {
        return None;
    }
    let (model, report) = match (i.vid, i.pid, c.UsagePage, c.Usage) {
        (0x054c, 0x0d5e, 0xff01, 0x20) if instance.contains("&MI_03") => (Model::Pulse, 0xb0),
        (0x0ecb, 0x2088, 0xff13, 1) => (Model::Quantum, 8),
        (0x24ae, pid, 0xff00, 2) if len >= 9 && vt(pid) => (Model::Rapoo, 7),
        _ => return None,
    };
    i.descriptor
        .supports(HidP_Input, report, len)
        .then_some(model)
}

fn vt(pid: u16) -> bool {
    // VT receivers and cable interfaces have different high bytes.
    match pid >> 8 {
        0x14 | 0x46 => {
            matches!(pid as u8,0x10..=0x15|0x17|0x18|0x20|0x22|0x23|0x44|0x4a|0x51..=0x53|
            0x59|0x5b|0x5d|0x60|0x62|0x64|0x66|0x68|0x6a|0x6c|0x6d|0x71|0x73..=0x78|0xa1|0xa2|0xa4|0xa5|0xa8..=0xaa)
        }
        0x1b | 0x4b => matches!(pid as u8,1..=4|6|8..=12|14..=21),
        _ => false,
    }
}

impl Model {
    pub(super) fn read(self, ch: &Channel, product: String) -> Option<Device> {
        let (name, kind) = match self {
            Self::Pulse => ("Sony PULSE 3D".to_string(), Kind::Headphones),
            Self::Quantum => ("JBL Quantum 910".to_string(), Kind::Headphones),
            Self::Rapoo => (
                if product.is_empty() {
                    "Rapoo VT".into()
                } else {
                    product
                },
                Kind::Mouse,
            ),
        };
        let level = ch.listen(&[], |r| {
            let value = match self {
                Self::Pulse if r[0] == 0xb0 && r[4] & 8 != 0 => r[3],
                Self::Quantum if r[0] == 8 => r[1],
                Self::Rapoo
                    if r[0] == 7
                        && r[2] <= 6
                        && (1..=3).contains(&r[7])
                        && r.get(12).is_none_or(|&page| page <= 7) =>
                {
                    r[8]
                }
                _ => return None,
            };
            (value <= 100).then_some(Level::Percent(value))
        })?;
        Some(Device {
            name,
            kind,
            level,
            container: None,
        })
    }
}
