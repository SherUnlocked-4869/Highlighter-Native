use super::*;
use Profile::*;

pub(super) fn identify(i: &Interface, id: Id, mi: Option<&str>) -> Option<Profile> {
    let len = i.caps.FeatureReportByteLength;
    Some(match id {
        // CompX: use the exact control collection, never a keyboard's
        // 20-byte report or the Dragonfly 3's unrelated 0xf508 interface.
        (
            0x3554,
            0xf502
            | 0xf503
            | 0xf505
            | 0xf506
            | 0xf50a
            | 0xf50b
            | 0xf512
            | 0xf515
            | 0xf517
            | 0xf527
            | 0xf58a
            | 0xf58c..=0xf58f
            | 0xf5f4
            | 0xf5f6
            | 0xf5f7
            | 0xfb12
            | 0xfb26
            | 0xfb3e
            | 0xfb56
            | 0xfb57
            | 0xfc0a,
            0xff02,
            2,
        )
        | (0x373b, 0x11fe | 0x11ed | 0x11b6 | 0x11d9 | 0x1303, 0xff02, 2)
        | (0x373b, 0x1085 | 0x1271..=0x1273, 0xff04, 2)
        | (0x3537, 0x2106, 0xff02, 2)
        | (0x35bb, 0xd011 | 0xd013 | 0xd017, 0xff02, 2)
            if i.pair(17, 8) =>
        {
            CompX
        }
        (0x25a7, 0xfa7b | 0xfa7c, 0xff02, 2) if matches!(len, 17 | 65) && i.feature(len, 8) => {
            CompXFeature(len)
        }
        (0x258a, 0x2022, 0xffa0, _) | (0x3973, 0x0210 | 0x0214 | 0x0215, 0xffa0, 2)
            if i.feature(65, 0) =>
        {
            Sino
        }
        (
            0x1532,
            0x00a5
            | 0x00a6
            | 0x00b3
            | 0x00b4
            | 0x00b6..=0x00b9
            | 0x00bf
            | 0x00c0
            | 0x00c1
            | 0x00c5
            | 0x00c8
            | 0x00cd
            | 0x00d1
            | 0x00d4
            | 0x00d7
            | 0x00db
            | 0x00df
            | 0x00e0
            | 0x00e3
            | 0x00e6
            | 0x00f0,
            _,
            _,
        ) if i.feature(91, 0) => Razer,
        (0x24ae, 0x1870, 0xff00, 0x0e) if len == 0 && i.pair(32, 0xba) => Rapoo,
        (0x1038, 0x1830 | 0x1872, 0xffc0, 1) if mi == Some("03") && i.pair(65, 0) => Rival,
        (
            0x1038,
            0x1838 | 0x1878 | 0x1852 | 0x185c | 0x1860 | 0x1858 | 0x1874 | 0x1840,
            0xffc0,
            1,
        ) if mi == Some("03") && i.pair(65, 0) => Aerox,
        (0x03f0, 0x0d97 | 0x0f98, 0xff00, _)
            if mi == Some("02") && i.caps.OutputReportByteLength >= 52 && output(i, 0x50, 0x51) =>
        {
            Haste
        }
        _ => return None,
    })
}

fn compx(ch: &Channel, feature: Option<u16>) -> Option<Level> {
    let mut request = vec![0; usize::from(feature.unwrap_or(17))];
    request[0] = 8;
    request[1] = 4;
    request[16] = 0x55 - 8 - 4;
    let decode = |r: &[u8]| {
        let frame = r.get(..17)?;
        if !frame.starts_with(&[8, 4, 0])
            || !(1..=10).contains(&frame[5])
            || frame.iter().copied().fold(0u8, u8::wrapping_add) != 0x55
        {
            return None;
        }
        percent(frame[6])
    };
    if feature.is_some() {
        decode(&ch.feature(&request, Some(25))?)
    } else {
        ch.exchange(&request, decode)
    }
}

fn razer(ch: &Channel, pid: u16) -> Option<Level> {
    // Class 7, command 0x80 is the charge gauge. No profile or DPI reads.
    let checksum = |packet: &[u8]| packet[3..89].iter().fold(0u8, |s, &b| s ^ b);
    let ids: &[u8] = match pid {
        0x00a5 | 0x00a6 | 0x00b6..=0x00b8 | 0x00c0 | 0x00c1 => &[0xff, 0x1f, 0x3f, 0x9f],
        _ => &[0x1f],
    };
    for &tx in ids {
        let mut query = [0u8; 91];
        query[2] = tx;
        query[6..9].copy_from_slice(&[2, 7, 0x80]);
        query[89] = checksum(&query);
        let Some(r) = ch.feature(&query, Some(32)) else {
            continue;
        };
        if r.len() != 91
            || r[0] != 0
            || r[1] != 2
            || r[2..6] != [tx, 0, 0, 0]
            || !(2..=80).contains(&r[6])
            || r[7..9] != [7, 0x80]
            || r[89] != checksum(&r)
            || r[90] != 0
        {
            continue;
        }
        return percent(((u16::from(r[10]) * 100 + 127) / 255) as u8);
    }
    None
}

fn rapoo(ch: &Channel) -> Option<Level> {
    ch.pause(30)?;
    ch.control_output(&[0xba, 0xa5, 0xaa])?;
    for _ in 0..5 {
        ch.pause(20)?;
        let frame = ch.raw_report(false, 0xba, 32)?;
        if frame.len() != 32 {
            return None;
        }
        match frame[..3] {
            [2, _, _] => continue,
            [1, 1 | 2, n @ 1..=100] => return percent(n),
            _ => return None,
        }
    }
    None
}

pub(super) fn aerox(ch: &Channel) -> Option<Level> {
    ch.control_output(&[0, 0xd2])?;
    ch.listen(&[], |r| {
        if !r.starts_with(&[0, 0xd2]) {
            return None;
        }
        match r[2] & 0x7f {
            n @ 1..=21 => Some(Level::Estimated((n - 1) * 5)),
            n @ 22..=100 => percent(n),
            _ => None,
        }
    })
}

pub(super) fn read(p: Profile, ch: &Channel, pid: u16, name: &mut String) -> Option<Level> {
    match p {
        CompX => compx(ch, None),
        CompXFeature(len) => compx(ch, Some(len)),
        Razer => razer(ch, pid),
        Rapoo => {
            *name = "Rapoo MT760 series".into();
            rapoo(ch)
        }
        Sino => {
            let mut query = [0; 65];
            query[3..7].copy_from_slice(&[2, 2, 0, 0x83]);
            let r = ch.feature(&query, Some(90))?;
            let frame = r
                .windows(8)
                .find(|w| matches!(w[0], 0xa1 | 0xa2) && w[3..6] == [2, 0, 0x83])?;
            percent(frame[7])
        }
        Rival => {
            ch.control_output(&[0, 0xaa, 1])?;
            ch.listen(&[], |r| {
                if r.starts_with(&[0, 0xaa]) && r[2..].iter().any(|&v| v != 0) {
                    percent(r[2])
                } else {
                    None
                }
            })
        }
        Aerox => aerox(ch),
        Haste => ch.exchange(&[0x50, 2], |r| match r {
            [0x51, 2, value, ..] => percent(*value),
            _ => None,
        }),
        _ => None,
    }
}
