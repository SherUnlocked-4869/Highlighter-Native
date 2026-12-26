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
}

// Absence is normal for legacy libraries and histories without known sources.
// An unreadable companion is different. Keep its bytes untouched on subsequent
// saves, including automatic expiry and retries. A fresh load can restore trust.
#[derive(Default)]
pub(super) struct State {
    unavailable: Arc<AtomicBool>,
    fingerprint: Option<[u8; 32]>,
    bytes: usize,
}

impl State {
    pub(super) fn new(unavailable: Arc<AtomicBool>) -> Self {
        Self {
            unavailable,
            ..Self::default()
        }
    }

    pub(super) fn invalidate(&self) {
        self.unavailable.store(true, Ordering::Release);
    }

    pub(super) fn load(&mut self, root: &Path, index: &[u8]) -> (ByRecord, usize) {
        let path = root.join(FILE);
        let result = (|| {
            match fs::symlink_metadata(&path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(ByRecord::new()),
                Ok(meta) if meta.is_file() => {
                    self.bytes = meta.len().min(MAX_SIZE as u64 + 8192) as usize;
                }
                _ => return Err(bad()),
            }
            let (plain, sealed) = read(&path, MAX_SIZE, index)?;
            let names = decode(plain.data())?;
            self.fingerprint = Some(records::digest(&sealed).ok_or_else(bad)?);
            self.bytes = sealed.len();
            Ok(names)
        })();
        let names = result.unwrap_or_else(|_| {
            self.invalidate();
            ByRecord::new()
        });
        (names, self.bytes)
    }

    // Check the exact sealed generation on the worker before a filtered
    // deletion, and again before replacing or removing a known companion.
    pub(super) fn check(&self, root: &Path) -> bool {
        if self.unavailable.load(Ordering::Acquire) {
            return false;
        }
        let path = root.join(FILE);
        let same = match (self.fingerprint, fs::symlink_metadata(&path)) {
            (None, Err(e)) => e.kind() == io::ErrorKind::NotFound,
            (Some(expected), Ok(meta)) if meta.is_file() && meta.len() == self.bytes as u64 => {
                let mut sealed = Vec::with_capacity(self.bytes);
                fs::File::open(path)
                    .and_then(|file| file.take(self.bytes as u64 + 1).read_to_end(&mut sealed))
                    .is_ok()
                    && records::digest(&sealed) == Some(expected)
            }
            _ => false,
        };
        if !same {
            self.invalidate();
        }
        same
    }

    pub(super) fn save(&mut self, names: Names, root: &Path, index: &[u8]) -> io::Result<usize> {
        if !self.check(root) {
            return Ok(self.bytes);
        }
        if names.0.is_empty() {
            if self.fingerprint.is_some() {
                fs::remove_file(root.join(FILE))?;
            }
            self.fingerprint = None;
            self.bytes = 0;
        } else {
            // A failed replacement is a failed write, never a request to
            // remove the previous table. Let the normal retry path retry it.
            let blob = write(&root.join(FILE), &names.0, index)?;
            self.fingerprint = Some(records::digest(blob.data()).ok_or_else(bad)?);
            self.bytes = blob.data().len();
        }
        Ok(self.bytes)
    }
}

fn decode(data: &[u8]) -> io::Result<ByRecord> {
    let mut input = data.strip_prefix(MAGIC).ok_or_else(bad)?;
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
    Ok(names)
}
