//! Battery-only USB profiles. A shared VID or a display name alone is never
//! enough to select a vendor command. See docs/progress.md for wire references.
mod audio;
mod keyboards;
mod mice;
use super::*;

#[derive(Clone, Copy)]
pub(super) enum Profile {
    CompX,
    CompXFeature(u16),
    Sino,
    Razer,
    Rapoo,
    Rival,
    Aerox,
    Haste,
    Via,
    Vgn,
    Aula,
    Ajazz(u8),
    Keychron(u16),
    Ikbc,
    Alienware,
    Apex,
    Arctis,
    ProX,
    Astro,
    Maxwell,
    Cloud,
    Headset55,
}

pub(super) fn identify(i: &Interface, instance: &str) -> Option<Profile> {
    let c = &i.caps;
    let mi = instance
        .split('\\')
        .nth(1)?
        .split('&')
        .find_map(|s| s.strip_prefix("MI_"));
    let id = (i.vid, i.pid, c.UsagePage, c.Usage);
    mice::identify(i, id, mi)
        .or_else(|| keyboards::identify(i, id, mi))
        .or_else(|| audio::identify(i, id, mi))
}

type Id = (u16, u16, u16, u16);

fn percent(value: u8) -> Option<Level> {
    (value <= 100).then_some(Level::Percent(value))
}

fn output(i: &Interface, out: u8, input: u8) -> bool {
    let c = &i.caps;
    (8..=65).contains(&c.InputReportByteLength)
        && (8..=65).contains(&c.OutputReportByteLength)
        && i.descriptor
            .supports(HidP_Input, input, c.InputReportByteLength)
        && i.descriptor
            .supports(HidP_Output, out, c.OutputReportByteLength)
}

impl Profile {
    pub(super) fn feature_only(self) -> bool {
        matches!(
            self,
            Self::CompXFeature(_)
                | Self::Sino
                | Self::Razer
                | Self::Keychron(_)
                | Self::Ikbc
                | Self::Alienware
        )
    }

    pub(super) fn read(self, ch: &Channel, pid: u16, mut name: String) -> Option<Device> {
        use Profile::*;
        let (kind, level) = match self {
            CompX | CompXFeature(_) | Sino | Razer | Rapoo | Rival | Aerox | Haste => {
                (Kind::Mouse, mice::read(self, ch, pid, &mut name)?)
            }
            Via | Vgn | Aula | Ajazz(_) | Keychron(_) | Ikbc | Alienware | Apex => {
                (Kind::Keyboard, keyboards::read(self, ch, &name)?)
            }
            Arctis | ProX | Astro | Maxwell | Cloud | Headset55 => {
                (Kind::Headphones, audio::read(self, ch, pid, &mut name)?)
            }
        };
        // Shared dongle names are not model identities. Only replace one
        // when the selected protocol and PID establish a specific family.
        if matches!(
            name.to_ascii_lowercase().as_str(),
            "" | "usb receiver"
                | "wireless receiver"
                | "2.4g wireless receiver"
                | "2.4g receiver"
                | "2.4g wireless device"
                | "rf dongle"
        ) {
            let label = match (self, pid) {
                (Haste, _) => "HyperX Pulsefire Haste 2",
                (Cloud, _) => "HyperX Cloud III S",
                (Maxwell, _) => "Audeze Maxwell",
                (Arctis, 0x220e) => "SteelSeries Arctis 7+",
                (Arctis, 0x2212) => "SteelSeries Arctis 7P+",
                (Arctis, 0x2216) => "SteelSeries Arctis 7X+",
                (Arctis, 0x2232 | 0x2253) => "SteelSeries Arctis Nova 5",
                (Arctis, 0x2269 | 0x226d) => "SteelSeries Arctis Nova 3",
                (Arctis, _) => "SteelSeries Arctis Nova 7",
                (Rival, _) => "SteelSeries Rival 3",
                (Apex, 0x1644) => "SteelSeries Apex Pro TKL",
                (Apex, _) => "SteelSeries Apex Pro Mini",
                (Vgn, _) => "VGN / VXE 2.4G",
                (Keychron(_), _) => "Keychron Wireless",
                (Ikbc, _) => "iKBC W200 / W210",
                (Alienware, _) => "Alienware Pro Wireless",
                (CompX, 0xf58a | 0xf58c..=0xf58f | 0x1085 | 0x1271..=0x1273 | 0x2106) => "VXE R1",
                (CompX, 0xf502 | 0xf503 | 0xf505 | 0xf506 | 0xf50a | 0xf50b) => "Dragonfly F1",
                (CompX, 0xfb56 | 0xfb57) => "VGN Dragonfly F2 Master+",
                (CompX, 0xf5f4 | 0xf5f6 | 0xf5f7 | 0xf517 | 0xf515) => "Scyrox",
                (CompX, 0xd011) => "HECATE G2M Pro",
                (CompX, 0xd013 | 0xd017) => "HECATE G5M",
                (CompX | CompXFeature(_), _) => "CompX 2.4G",
                (Razer, _) => "Razer Wireless",
                _ => "",
            };
            if !label.is_empty() {
                name = label.into();
            }
        }
        if name.is_empty() {
            return None;
        }
        Some(Device {
            name,
            kind,
            level,
            container: None,
        })
    }
}
