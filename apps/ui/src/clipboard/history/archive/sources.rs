//! Optional companion to the unchanged V1 index. A replaced index (including
//! one written by an older build) cannot unlock names from an older snapshot.
use super::*;
use crate::clipboard::native::valid_source;

const FILE: &str = "sources.bin";
const MAGIC: &[u8; 8] = b"HLNSRC01";
const MAX_SIZE: usize = MAGIC.len() + MAX_INDEX * (17 + 128);
type ByRecord = HashMap<(usize, u64), Arc<str>>;

#[derive(Default)]
pub(super) struct Names(Vec<u8>);
impl Names {
    pub(super) fn append(&mut self, meta: &Meta) {
        let Some(name) = &meta.source else { return };
        if self.0.is_empty() {
            self.0.extend_from_slice(MAGIC);
        }
        self.0.extend_from_slice(&meta.id.to_le_bytes());
        self.0.extend_from_slice(&meta.stamp.to_le_bytes());
        self.0.push(name.len() as u8);
        self.0.extend_from_slice(name.as_bytes());
    }

    pub(super) fn save(self, root: &Path, encrypted_index: &[u8]) -> io::Result<usize> {
        if !self.0.is_empty()
            && let Ok(blob) = write(&root.join(FILE), &self.0, encrypted_index)
        {
            return Ok(blob.data().len());
        }
        // The history itself is already committed. Drop any stale names if
        // the new optional file could not be written or has no remaining rows.
        remove(root)?;
        Ok(0)
    }
}

pub(super) fn remove(root: &Path) -> io::Result<()> {
    match fs::remove_file(root.join(FILE)) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

pub(super) fn load(root: &Path, encrypted_index: &[u8]) -> io::Result<(ByRecord, usize)> {
    let (plain, sealed) = read(&root.join(FILE), MAX_SIZE, encrypted_index)?;
    let mut input = plain.data().strip_prefix(MAGIC).ok_or_else(bad)?;
    let mut names = HashMap::new();
    while !input.is_empty() {
        let (header, body) = input.split_at_checked(17).ok_or_else(bad)?;
        let id = usize::from_le_bytes(header[..8].try_into().unwrap());
        let stamp = u64::from_le_bytes(header[8..16].try_into().unwrap());
        let (raw, rest) = body.split_at_checked(header[16] as usize).ok_or_else(bad)?;
        let name = std::str::from_utf8(raw).map_err(|_| bad())?;
        if names.len() == MAX_INDEX
            || id == 0
            || stamp == 0
            || !valid_source(name)
            || names.insert((id, stamp), Arc::<str>::from(name)).is_some()
        {
            return Err(bad());
        }
        input = rest;
    }
    Ok((names, sealed.len()))
}
