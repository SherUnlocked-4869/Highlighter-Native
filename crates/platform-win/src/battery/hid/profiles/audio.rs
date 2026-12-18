use super::*;
use Profile::*;

pub(super) fn identify(i: &Interface, id: Id, mi: Option<&str>) -> Option<Profile> {
    Some(match id {
        (0x1038, 0x220e | 0x2212 | 0x2216, 0xffc0, 1) if mi == Some("03") && i.pair(65, 0) => {
            Arctis
        }
        (
            0x1038,
            0x2232 | 0x2253 | 0x2269 | 0x226d | 0x2202 | 0x2206 | 0x22a4 | 0x220a | 0x223a | 0x227a
            | 0x22a1 | 0x227e | 0x2258 | 0x229e | 0x22ad | 0x22a5 | 0x22a9 | 0x22a7 | 0x2298,
            0xffc0,
            1,
        ) if i.pair(65, 0) => Arctis,
        (0x046d, 0x0af7, 0xffa0, _) if i.pair(64, 0x51) => ProX,
        (0x046d, 0x0b1c, 0xff32, 0x74) if i.pair(64, 2) => Astro,
        (0x3329, 0x4b19 | 0x4b1a, 0xff13, _) if i.pair(64, 5) => Maxwell,
        (0x03f0, 0x02cc | 0x06be, 0xff00..=0xffff, _) if i.pair(64, 0x0c) => Cloud,
        (0x38a6, 0x0001 | 0x001a | 0x0025 | 0x0027 | 0x0029, 0xff90, 1)
        | (0x36f9, 0xc001 | 0xf008 | 0xf001 | 0xf039 | 0xc009, 0xff90, 1)
        | (0x372e, 0x10bb, 0x0c, 1)
        | (0x2b0d, 0x0168, 0xff22 | 0xff82 | 0xff90, _)
        | (0x0d8c, 0x035b, 0xff02, 2)
            if i.pair(64, 0x55) =>
        {
            Headset55
        }
        (0x0d8c, 0x0334, 0xff02, 2) if mi == Some("03") && i.pair(64, 0x55) => Headset55,
        _ => return None,
    })
}

fn arctis(pid: u16, r: &[u8]) -> Option<Level> {
    if !r.starts_with(&[0, 0xb0]) {
        return None;
    }
    let step = |value| {
        if value <= 4 {
            Some(Level::Bars(value, 4))
        } else {
            None
        }
    };
    match pid {
        0x220e | 0x2212 | 0x2216 => {
            if matches!(r[2], 0 | 2 | 3) {
                step(r[3])
            } else {
                None
            }
        }
        0x2232 | 0x2253 | 0x2269 | 0x226d => {
            if r[2] == 3 {
                percent(r[4])
            } else {
                None
            }
        }
        _ if !(1..=3).contains(&r[4]) => None,
        0x2202 | 0x2206 | 0x22a4 | 0x220a | 0x223a | 0x227a => step(r[3]),
        _ => percent(r[3]),
    }
}

fn headset(ch: &Channel, pid: u16, name: &str) -> Option<Level> {
    if pid == 0x0168 && !name.eq_ignore_ascii_case("Lomz Clear W")
        || pid == 0x0334 && !name.eq_ignore_ascii_case("iKF-V11 Max")
    {
        return None;
    }
    ch.exchange(&[0x55, 0x65, 1], |r| {
        if !r.starts_with(&[0x55, 0x65]) {
            return None;
        }
        if r[2] == 0 {
            return match pid {
                0xc001 | 0xf008 | 0xf001 | 0xf039 | 0xc009 if r[3] > 0 => percent(r[3]),
                _ => None,
            };
        }
        if matches!(pid, 0x10bb | 0x0168) || matches!(r[3], 0 | 2 | 3) || (r[3] == 4 && r[2] == 100)
        {
            percent(r[2])
        } else {
            None
        }
    })
}

pub(super) fn read(p: Profile, ch: &Channel, pid: u16, name: &mut String) -> Option<Level> {
    match p {
        Arctis => ch.exchange(&[0, 0xb0], |r| arctis(pid, r)),
        Headset55 => headset(ch, pid, name),
        ProX => {
            *name = "Logitech G PRO X 2 LIGHTSPEED".into();
            ch.exchange(&[0x51, 8, 0, 3, 0x1a, 0, 3, 0, 4, 0x0a], |r| {
                if !r.starts_with(&[0x51, 0x0b]) || r[8] != 4 {
                    return None;
                }
                percent(r[10])
            })
        }
        Astro => {
            *name = "Logitech Astro A50 Gen 5".into();
            ch.exchange(&[2, 0x0c, 3, 0, 6, 0x0c], |r| {
                if !r.starts_with(&[2, 0x0c]) || r[4] != 6 {
                    return None;
                }
                percent(r[6])
            })
        }
        Maxwell => ch.exchange(&[5, 0x5d, 4, 0, 0xd6, 0x0c], |r| {
            if !r.starts_with(&[5, 0x5d]) || r[4..6] != [0xd6, 0x0c] {
                return None;
            }
            percent(r[6])
        }),
        Cloud => ch.exchange(&[0x0c, 2, 3, 1, 0, 6], |r| {
            if r[0] != 0x0c || r[5] != 6 {
                return None;
            }
            percent(r[6])
        }),
        _ => None,
    }
}
