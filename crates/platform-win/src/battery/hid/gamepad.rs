//! Passive controller battery reports only. Do not switch Bluetooth modes,
//! request calibration data or hold on to buttons and axes.
use super::*;

#[derive(Clone, Copy)]
pub(super) enum Model {
    DualSense,
    Edge,
    DualShock,
    Adapter,
    Pro,
    Left,
    Right,
}

pub(super) fn identify(i: &Interface) -> Option<Model> {
    if (i.caps.UsagePage, i.caps.Usage) != (1, 5) {
        return None;
    }
    Some(match (i.vid, i.pid, i.caps.InputReportByteLength) {
        (0x054c, 0x0ce6, 64 | 78) => Model::DualSense,
        (0x054c, 0x0df2, 64 | 78) => Model::Edge,
        (0x054c, 0x05c4 | 0x09cc, 64 | 78) => Model::DualShock,
        (0x054c, 0x0ba0, 64) => Model::Adapter,
        (0x057e, 0x2009, 49..=362) => Model::Pro,
        (0x057e, 0x2006, 49..=362) => Model::Left,
        (0x057e, 0x2007, 49..=362) => Model::Right,
        _ => return None,
    })
}

fn bluetooth_crc(frame: &[u8]) -> bool {
    let (body, end) = frame.split_at(frame.len() - 4);
    let mut crc = u32::MAX;
    for b in std::iter::once(&0xa1).chain(body) {
        crc ^= u32::from(*b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 == 1 { 0xedb8_8320 } else { 0 };
        }
    }
    end == (!crc).to_le_bytes()
}

impl Model {
    fn level(self, frame: &[u8]) -> Option<Level> {
        use Model::*;
        let battery = match (self, frame.len(), frame[0]) {
            (Pro | Left | Right, 49.., 0x30) => {
                let bars = frame[2] >> 5;
                return (bars <= 4).then_some(Level::Bars(bars, 4));
            }
            (DualSense | Edge, 64, 1) => frame[53],
            (DualSense | Edge, 78, 0x31) if bluetooth_crc(frame) => frame[54],
            (DualShock, 64, 1) => frame[30],
            (Adapter, 64, 1) if frame[31] & 4 == 0 => frame[30],
            (DualShock, 78, 0x11) if bluetooth_crc(frame) => frame[32],
            _ => return None,
        };
        if matches!(self, DualSense | Edge) {
            match battery >> 4 {
                0 | 1 => (),
                2 => return Some(Level::Bars(10, 10)),
                _ => return None,
            }
        }
        let bars = battery & 15;
        (bars <= 10).then_some(Level::Bars(bars, 10))
    }

    pub(super) fn read(self, ch: &Channel) -> Option<Device> {
        let level = ch.listen(&[], |frame| self.level(frame))?;
        let name = match self {
            Self::DualSense => "Sony DualSense",
            Self::Edge => "Sony DualSense Edge",
            Self::DualShock | Self::Adapter => "Sony DualShock 4",
            Self::Pro => "Nintendo Switch Pro",
            Self::Left => "Nintendo Joy-Con (L)",
            Self::Right => "Nintendo Joy-Con (R)",
        };
        Some(Device {
            name: name.into(),
            level,
            kind: Kind::Gamepad,
            container: None,
        })
    }
}
