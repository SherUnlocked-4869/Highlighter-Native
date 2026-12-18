use super::*;
use Profile::*;

pub(super) fn identify(i: &Interface, id: Id, mi: Option<&str>) -> Option<Profile> {
    let len = i.caps.FeatureReportByteLength;
    Some(match id {
        (0x320f, 0x5088, 0xff1c, 0x92) | (0x373b, 0x1012, 0xff1c, 0x92) if i.pair(64, 4) => Vgn,
        (0x0c45, 0xfefe, 0xff60, 0x61) if mi == Some("03") && i.pair(33, 0) => Aula,
        (0x0c45, 0xfefe, 0xff60, 0x61) if mi == Some("03") && i.pair(65, 0) => Ajazz(2),
        (0x0c45, 0x8039, 0xff68, 0x61) if mi == Some("02") && i.pair(65, 0) => Ajazz(0),
        (0x3434, 0xd028 | 0xd031 | 0xd048, _, _) if mi == Some("04") && keychron(i, len) => {
            Keychron(len)
        }
        (0x3434, 0xd026, 0xffc1, 1) if mi == Some("01") && keychron(i, len) => Keychron(len),
        (0x1a81, 0x1202, 0xff02, 2)
            if mi == Some("01")
                && i.caps.InputReportByteLength == 0
                && i.caps.OutputReportByteLength == 0
                && i.feature(8, 6) =>
        {
            Ikbc
        }
        (0x413c, 0x211d, 0xff00, 1) if i.feature(65, 0) => Alienware,
        (0x1038, 0x1644 | 0x1624, 0xffc0, 1) if mi == Some("03") && i.pair(65, 0) => Apex,
        // Several proprietary endpoints share VIA's raw HID usage. Keep
        // them out of the optional custom-get battery extension.
        (vid, pid, 0xff60, 0x61)
            if !matches!(
                vid,
                0x0b05
                    | 0x046d
                    | 0x1532
                    | 0x24ae
                    | 0x258a
                    | 0x36b0
                    | 0x372e
                    | 0x373b
                    | 0x3837
                    | 0x38a6
                    | 0x391d
            ) && !matches!(
                (vid, pid),
                (0x05ac, 0x024f) | (0x0c45, 0xfefe | 0xfefc | 0x8039) | (0x342d, 0xe411 | 0xe537)
            ) && i.pair(33, 0) =>
        {
            Via
        }
        _ => return None,
    })
}

fn keychron(i: &Interface, len: u16) -> bool {
    (21..=65).contains(&len) && i.feature(len, 0xb3) && i.feature(len, 0xb4)
}

pub(super) fn read(p: Profile, ch: &Channel, name: &str) -> Option<Level> {
    match p {
        Via => ch.exchange(&[0, 8, 0, 7], |r| {
            if !r.starts_with(&[0, 8, 0, 7]) || r[4] == 0 {
                return None;
            }
            percent(r[4])
        }),
        Vgn => ch.exchange(&[4, 0, 0, 0x1a, 6], |r| {
            if !r.starts_with(&[4, 0, 0, 0x1a, 6]) {
                return None;
            }
            percent(r[8])
        }),
        Aula if name.eq_ignore_ascii_case("AULA F87ProV2D Dongle") => {
            ch.exchange(&[0, 0xaa, 0x10, 0x18, 0], |r| {
                if !r.starts_with(&[0, 0x55, 0x10, 0x18, 0, 0]) {
                    return None;
                }
                percent(r[26])
            })
        }
        Ajazz(mode) => {
            let expected = if mode == 0 {
                "AK980 PRO"
            } else {
                "AJAZZ AK980 PRO 2.4G"
            };
            if !name.eq_ignore_ascii_case(expected) {
                return None;
            }
            ch.exchange(&[0, 0xaa, 0x10, 48, 0, 0, 0, 1], |r| {
                if !r.starts_with(&[0, 0x55, 0x10]) || !(19..=48).contains(&r[3]) {
                    return None;
                }
                let payload = &r[9..];
                if payload[4..8] != [0x45, 0x0c, 0x39, 0x80] || payload[16] != mode {
                    return None;
                }
                percent(payload[17])
            })
        }
        Keychron(len) => {
            let mut query = vec![0; len.into()];
            query[..2].copy_from_slice(&[0xb3, 6]);
            let r = ch.feature_reply(&query, Some(20), 0xb4)?;
            if !r.starts_with(&[0xb4, 6]) {
                return None;
            }
            percent(*r.get(20)?)
        }
        Ikbc => {
            let r = ch.raw_report(true, 6, 8)?;
            if r.len() != 8 || !matches!(r[0], 0 | 6) || r[1..7] != [0; 6] || r[7] == 0 {
                return None;
            }
            percent(r[7])
        }
        Alienware => {
            let mut request = [0; 65];
            request[1..3].copy_from_slice(&[0x0e, 0xa1]);
            let r = ch.feature(&request, Some(25))?;
            if r.len() < 5 || !r.starts_with(&[0, 0x0e, 0xa1]) {
                return None;
            }
            percent(r[3])
        }
        Apex => {
            ch.control_output(&[0, 0xbc])?;
            ch.listen(&[], |r| r.starts_with(&[0, 0xbc, 1]).then_some(()))?;
            mice::aerox(ch)
        }
        _ => None,
    }
}
