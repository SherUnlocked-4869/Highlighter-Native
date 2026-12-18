//! Battery and identity fields only. Interface gates and fixed sizes are in
//! mchose.rs. Protocol references and known gaps are in docs/progress.md.
use super::Channel;
use std::sync::atomic::{AtomicU8, Ordering};

fn xor(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |a, &b| a ^ b)
}

fn sum(bytes: &[u8]) -> u8 {
    bytes.iter().copied().fold(0, u8::wrapping_add)
}

pub(super) fn mouse_4d(ch: &Channel, pid: u16) -> Option<u8> {
    ch.exchange(&[0x4d, 1, 1, 0, 0, 9, 0, 0, 8], |r| {
        let end = 8 + usize::from(r[3]);
        if r[..2] != [0x4d, 1]
            || r[2] > 1
            || !(22..=r.len()).contains(&end)
            || r[4..10] != [0, 9, 0, 0, 0x37, 0x38]
            || (r[2] == 1 && r.get(end) != Some(&xor(&r[2..end])))
            || !matches!(r[18], 1 | 2)
            || (pid == 0x101d && r[20] == 0)
        {
            return None;
        }
        Some(r[20])
    })
}

pub(super) fn g3(ch: &Channel) -> Option<u8> {
    ch.exchange(&[0, 0x55, 0x30, 0xa5, 0x0b, 0x2e, 1, 1, 1], |r| {
        (r.starts_with(&[0, 0xaa, 0x30]) && r[9] != 0).then_some(r[9])
    })
}

pub(super) fn inverted(ch: &Channel, id: u8, pid: u16) -> Option<u8> {
    let mut query = [0; 65];
    query[0] = id;
    query[1..if id == 0x11 { 21 } else { 65 }].fill(0xff);
    query[1] = !6u8;
    let r = if pid == 0x100c {
        ch.feature(&query[..21], None)?
    } else {
        ch.feature(&query, Some(120))?
    };
    if r.len() < 13 || !r.starts_with(&[id, !6u8]) {
        return None;
    }
    let vendor = u16::from_le_bytes([!r[2], !r[3]]);
    let model = u16::from_le_bytes([!r[4], !r[5]]);
    let valid = match pid {
        0x1021 => vendor == 0x5253 && model == 0x0010,
        0x1101 | 0x1102 | 0x100c => {
            matches!(vendor, 0x3837 | 0x41e4) && matches!(model, 0x1101 | 0x1102 | 0x100c)
        }
        _ => matches!(vendor, 0x3837 | 0x41e4 | 0x5253) && !matches!(model, 0 | 0xffff),
    };
    let link = !r[10];
    let percent = !r[11];
    // RF mode with the online bit clear can return stale state.
    (valid && (link & 7 != 1 || link & 8 != 0) && percent != 0).then_some(percent)
}

pub(super) fn legacy(ch: &Channel) -> Option<u8> {
    let mut request = [0; 65];
    request[3..7].copy_from_slice(&[2, 2, 0, 0x83]);
    let r = ch.feature(&request, Some(34))?;
    let body = r.strip_prefix(&[0]).unwrap_or(&r);
    (body.len() >= 8 && body[0] == 0xa1 && body[4..6] == [0, 0x83] && body[7] != 0).then(|| body[7])
}

pub(super) fn qhw(ch: &Channel) -> Option<u8> {
    static SEQUENCE: AtomicU8 = AtomicU8::new(1);
    let seq = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    ch.exchange(&[0x4d, 1, 3, 0, 4, 9, 0, seq, 0x0e ^ seq], |r| {
        (r[..2] == [0x4d, 1]
            && matches!(r[2], 1 | 3)
            && r[3..8] == [2, 4, 9, 0, seq]
            && r[8] <= 2
            && r[10] == xor(&r[2..10]))
        .then_some(r[9])
    })
}

// Query just the 56 bytes covering the battery field. G87 keeps this in
// the active profile. K99 can freeze the field while on external power.
pub(super) fn glw(ch: &Channel, name: &str) -> Option<u8> {
    let read = |cmd: u8, offset: u8| {
        let header = [0, 0x55, cmd, 0, 56u8.wrapping_add(offset), 56, offset];
        ch.exchange(&header, |r| {
            if r[..4] != [0, 0xaa, cmd, 0] || r[5..9] != [56, offset, 0, 0] || r[4] != sum(&r[5..])
            {
                return None;
            }
            <[u8; 56]>::try_from(&r[9..]).ok()
        })
    };
    let offset = if name.eq_ignore_ascii_case("MCHOSE G87 V2 2.4G") {
        let base = read(4, 0)?;
        let index = usize::from(base[0]);
        let mut slots = [base[2], base[3], base[4], base[5]];
        let slot = *slots.get(index)?;
        slots.sort_unstable();
        64 * if slots == [0, 1, 2, 3] { slot } else { base[0] }
    } else {
        0
    };
    let value = read(5, offset)?[32];
    if value & 128 != 0 && name.eq_ignore_ascii_case("MCHOSE K99 V3 2.4G") {
        return None;
    }
    Some(value & 127)
}

fn keyboard_model(ch: &Channel) -> Option<&'static str> {
    let mut request = [0; 20];
    request[..3].copy_from_slice(&[0x13, 5, 1]);
    request[19] = sum(&request[..19]);
    ch.exchange(&request, |r| {
        if !r.starts_with(&[0x13, 5, 1, 0]) {
            return None;
        }
        Some(match &r[5..11] {
            [3, 0, 0, 0, 0, 0x77] => "K99",
            [3, 0, 0, 0, 0, 0xd6] => "X75",
            [3, 0, 0, 0, 1, 0x15] => "G75 Pro",
            [3, 0, 0, 0, 1, 0x32] => "G98",
            [3, 0, 0, 0, 1, 0x74] => "GX87",
            [3, 0, 0, 0, 1, 0xc6] => "X75 V2",
            [3, 0, 0, 0, 1, 0xc7] => "KX75",
            [3, 0, 0, 0, 1, 0xdf] => "K99 V2",
            [3, 0, 0, 0, 2, 0x1c] => "G87",
            [10, 0, 0, 0, 0, 1] => "Z75",
            [10, 0, 0, 0, 0, 3] => "G98 Pro",
            [10, 0, 0, 0, 0, 9] => "Z75S",
            [10, 0, 0, 0, 0, 0x18] => "G98 V2",
            [10, 0, 0, 0, 0, 0x2b] => "UT98",
            _ => return None,
        })
    })
}

// The shared receiver's USB name alone cannot identify the attached keyboard.
pub(super) fn by(ch: &Channel, pid: u16, name: &mut String) -> Option<Option<u8>> {
    let model = if pid == 0x201b {
        "G87 V2"
    } else {
        keyboard_model(ch)?
    };
    if pid == 0x2004 && !matches!(model, "G98 V2" | "G98 Pro") {
        return None;
    }
    *name = format!("MCHOSE {model}");
    let mut request = [0; 20];
    request[..3].copy_from_slice(&[0x13, 0x4a, 1]);
    request[19] = sum(&request[..19]);
    let value = ch.exchange(&request, |r| {
        (r[..4] == [0x13, 0x4a, 1, 0] && r[5] > 0 && (r[19] == 0 || sum(&r[..19]) == r[19]))
            .then_some(r[5])
    });
    if pid == 0x2004 && keyboard_model(ch)? != model {
        return None;
    }
    Some(value)
}

pub(super) fn mc(ch: &Channel) -> Option<u8> {
    ch.exchange(&[0x55, 0xaa, 1, 0, 1, 0, 1, 0x0b], |r| {
        let end = 7 + usize::from(r[4]);
        if r[..3] != [0x55, 0xaa, 1]
            || r[3] > 1
            || !(10..64).contains(&end)
            || !matches!(&r[5..8], [0, 1, 0x0b] | [0, 4, 0x22])
            || r[8] == 0
        {
            return None;
        }
        let check = if r[3] == 1 { xor(&r[3..end]) } else { 0 };
        (check == r[end]).then_some(r[9] & 127)
    })
}

pub(super) fn v9(ch: &Channel, pid: u16) -> Option<u8> {
    ch.exchange(&[0x55, 0x65, 1], |r| {
        // Turbo/X9 can retain a frozen percentage while charging.
        (r[..2] == [0x55, 0x65] && (r[3] == 2 || pid == 0x385d && matches!(r[3], 0 | 3 | 4)))
            .then_some(r[2])
    })
}
