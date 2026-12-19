//! Shared by the archive and backup reader. Validate the entire generation
//! before a caller can interpret even the first row as an owned original.
use std::{collections::HashSet, io};

pub const V1: &[u8; 8] = b"HLNCLP01";
pub const V2: &[u8; 8] = b"HLNCLP02";
pub const MAX_ROWS: usize = 65_535;
pub const MAX_BYTES: usize = 16 + MAX_ROWS * 17;

pub struct Row {
    pub id: usize,
    pub stamp: u64,
    pub pinned: bool,
    pub isolated: bool,
}

pub fn decode(data: &[u8]) -> io::Result<(usize, Vec<Row>)> {
    let invalid = io::ErrorKind::InvalidData;
    if !(16..=MAX_BYTES).contains(&data.len()) || (data.len() - 16) % 17 != 0 {
        return Err(invalid.into());
    }
    let allowed = if &data[..8] == V2 {
        3 // pin and isolation bits
    } else if &data[..8] == V1 {
        1 // pin only
    } else {
        return Err(invalid.into());
    };
    let next = usize::from_le_bytes(data[8..16].try_into().unwrap());
    if next > usize::MAX / 2 {
        return Err(invalid.into());
    }
    let mut ids = HashSet::new();
    let mut rows = Vec::with_capacity((data.len() - 16) / 17);
    let mut ordinary = false;
    let mut isolated = false;
    for raw in data[16..].chunks_exact(17) {
        let id = usize::from_le_bytes(raw[..8].try_into().unwrap());
        let stamp = u64::from_le_bytes(raw[8..16].try_into().unwrap());
        let pinned = raw[16] & 1 != 0;
        let held = raw[16] & 2 != 0;
        if id == 0
            || id > next
            || stamp == 0
            || !ids.insert(id)
            || raw[16] > allowed
            || !held && (isolated || pinned && ordinary)
        {
            return Err(invalid.into());
        }
        isolated |= held;
        ordinary |= !pinned;
        rows.push(Row {
            id,
            stamp,
            pinned,
            isolated: held,
        });
    }
    Ok((next, rows))
}

// An absent index is a new library only if no original or companion is left.
pub fn ensure_empty(dir: &std::path::Path) -> io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let name = entry?.file_name().to_string_lossy().to_ascii_lowercase();
        if super::keep("History-v1", &name) {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    Ok(())
}
