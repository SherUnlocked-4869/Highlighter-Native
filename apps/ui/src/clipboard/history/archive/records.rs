//! The V1 .dat file remains the source of truth. Only the small, encrypted
//! summaries in this exact generation of records.bin may be used for display.
use super::*;
pub(super) mod watch;
pub(in crate::clipboard) use watch::Watch;
use std::sync::{Mutex, OnceLock};

pub(super) const FILE: &str = "summaries.bin";
const MAGIC: &[u8; 8] = b"HLNSUM02";
const HEADER: usize = 8 + 4 + 4 + 4 + 1 + 32 + 2 + 16;
const PREVIEW_BYTES: usize = 110 * 4;
const UNAVAILABLE: &str = "无法读取原记录，历史已保留";

pub(in crate::clipboard::history) fn fingerprint(content: &Content) -> Option<[u8; 32]> {
    let encoded;
    let bytes = match content {
        Content::Text(text) => text.as_bytes(),
        Content::Files(paths) => {
            encoded = formats::write_files(paths).ok()?;
            &encoded
        }
        _ => return None,
    };
    let mut digest = [0; 32];
    let ok = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            null(),
            0,
            bytes.as_ptr(),
            bytes.len().try_into().ok()?,
            digest.as_mut_ptr(),
            32,
        )
    };
    (ok >= 0).then_some(digest)
}

enum Backing {
    Pending(Content),
    Stored(PathBuf),
}

struct Inner {
    id: usize,
    kind: Category,
    count: usize,
    cost: usize,
    preview: Arc<str>,
    digest: [u8; 32],
    letters: OnceLock<u128>,
    backing: Mutex<Backing>,
    fault: Fault,
}

#[derive(Clone)]
pub(crate) struct Record(Arc<Inner>);
impl PartialEq for Record {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for Record {}

impl Record {
    // A missing bit rules out a record without touching its file. Collisions
    // only result in another normal substring check. Fold both lowercase
    // sigma forms together because the final form depends on surrounding text.
    pub(in crate::clipboard) fn letters(text: &str) -> u128 {
        let mut bits = 0;
        for c in text.chars().flat_map(char::to_lowercase) {
            let c = if c == 'ς' { 'σ' } else { c };
            let bit = (c as u32).wrapping_mul(0x9e37_79b9) >> 25;
            bits |= 1u128 << bit;
            if bits == u128::MAX {
                break;
            }
        }
        bits
    }
    fn mask(value: &Content) -> u128 {
        match value {
            Content::Text(text) => Self::letters(text),
            Content::Files(paths) => paths
                .iter()
                .fold(0, |bits, path| bits | Self::letters(path)),
            _ => u128::MAX,
        }
    }
    pub(in crate::clipboard) fn possible(&self, query: u128) -> bool {
        self.0
            .letters
            .get()
            .is_none_or(|letters| query & *letters == query)
    }
    pub(in crate::clipboard::history) fn offload(
        item: &mut Item,
        path: Option<PathBuf>,
        notify: &Notify,
    ) -> Option<()> {
        let digest = item.digest?;
        let kind = item.kind();
        let count = match &item.content {
            Content::Text(text) => text.chars().count(),
            Content::Files(paths) => paths.len(),
            _ => return None,
        };
        let letters = OnceLock::new();
        let backing = match path {
            Some(path) => {
                let _ = letters.set(Self::mask(&item.content));
                Backing::Stored(path)
            }
            None => Backing::Pending(std::mem::replace(
                &mut item.content,
                Content::Text(String::new()),
            )),
        };
        item.content = Content::Saved(Self(Arc::new(Inner {
            id: item.id,
            kind,
            count,
            cost: item.cost,
            preview: item.preview.clone(),
            digest,
            letters,
            backing: Mutex::new(backing),
            fault: Fault::new(notify),
        })));
        Some(())
    }
    pub(in crate::clipboard) fn kind(&self) -> Category {
        self.0.kind
    }
    pub(in crate::clipboard) fn count(&self) -> usize {
        self.0.count
    }
    pub(in crate::clipboard) fn preview(&self) -> Arc<str> {
        self.0.preview.clone()
    }
    pub(in crate::clipboard) fn cost(&self) -> usize {
        self.0.cost
    }
    pub(in crate::clipboard) fn candidate(&self, item: &Item) -> bool {
        self.0.cost == item.cost && Some(self.0.digest) == item.digest && self.0.kind == item.kind()
    }
    pub(in crate::clipboard) fn pending(&self) -> bool {
        self.0
            .backing
            .lock()
            .map_or(true, |backing| matches!(*backing, Backing::Pending(_)))
    }
    pub(super) fn committed(&self, path: PathBuf, original: &Content) {
        let _ = self.0.letters.set(Self::mask(original));
        if let Ok(mut backing) = self.0.backing.lock() {
            *backing = Backing::Stored(path);
        }
    }
    // Use the narrow text/drop bound even if an original is replaced with
    // another clipboard format. Verify ID, kind and digest before exposing it.
    pub(in crate::clipboard) fn original(&self) -> Result<Content, &'static str> {
        self.read_original().inspect_err(|_| self.0.fault.report())
    }
    pub(super) fn failed(&self) -> bool {
        self.0.fault.failed()
    }
    fn read_original(&self) -> Result<Content, &'static str> {
        let path = match &*self.0.backing.lock().map_err(|_| UNAVAILABLE)? {
            Backing::Pending(value) => return Ok(value.clone()),
            Backing::Stored(path) => path.clone(),
        };
        let (plain, _) = read(&path, formats::MAX_DROP_BYTES + 9, &[]).map_err(|_| UNAVAILABLE)?;
        let data = plain.data();
        if data.len() < 10 || data[..8] != self.0.id.to_le_bytes() {
            return Err(UNAVAILABLE);
        }
        let raw = &data[9..];
        let value = match (data[8], self.0.kind) {
            (1, Category::Text | Category::Link) if raw.len() == self.0.cost => Content::Text(
                std::str::from_utf8(raw)
                    .map_err(|_| UNAVAILABLE)?
                    .to_owned(),
            ),
            (2, Category::Files) => {
                Content::Files(formats::read_files(raw).map_err(|_| UNAVAILABLE)?)
            }
            _ => return Err(UNAVAILABLE),
        };
        if fingerprint(&value) != Some(self.0.digest) {
            return Err(UNAVAILABLE);
        }
        Ok(value)
    }
}

#[derive(Default)]
pub(super) struct Table(Vec<u8>);
impl Table {
    pub(super) fn append(&mut self, record: &Record, bytes: usize) {
        let entry = &record.0;
        let kind = match entry.kind {
            Category::Text => 1,
            Category::Link => 2,
            Category::Files => 3,
            _ => return,
        };
        if self.0.is_empty() {
            self.0.extend_from_slice(MAGIC);
        }
        self.0.extend_from_slice(&entry.id.to_le_bytes());
        self.0.extend_from_slice(&(bytes as u32).to_le_bytes());
        self.0.extend_from_slice(&(entry.cost as u32).to_le_bytes());
        self.0
            .extend_from_slice(&(entry.count as u32).to_le_bytes());
        self.0.push(kind);
        self.0.extend_from_slice(&entry.digest);
        self.0
            .extend_from_slice(&(entry.preview.len() as u16).to_le_bytes());
        self.0.extend_from_slice(
            &entry
                .letters
                .get()
                .copied()
                .unwrap_or(u128::MAX)
                .to_le_bytes(),
        );
        self.0.extend_from_slice(entry.preview.as_bytes());
    }
    pub(super) fn save(self, root: &Path, index: &[u8]) -> usize {
        let path = root.join(FILE);
        if !self.0.is_empty()
            && let Ok(sealed) = write(&path, &self.0, index)
        {
            return sealed.data().len();
        }
        let _ = fs::remove_file(path);
        0
    }
}

type Records = HashMap<usize, (Record, usize)>;
pub(super) fn load(root: &Path, index: &[u8], notify: &Notify) -> io::Result<(Records, usize)> {
    let (plain, sealed) = read(
        &root.join(FILE),
        MAGIC.len() + (HEADER + PREVIEW_BYTES) * MAX_INDEX,
        index,
    )?;
    let mut data = plain.data().strip_prefix(MAGIC).ok_or_else(bad)?;
    let mut records = HashMap::new();
    while !data.is_empty() {
        let (header, rest) = data.split_at_checked(HEADER).ok_or_else(bad)?;
        let id = usize::from_le_bytes(header[..8].try_into().unwrap());
        let bytes = u32::from_le_bytes(header[8..12].try_into().unwrap()) as usize;
        let cost = u32::from_le_bytes(header[12..16].try_into().unwrap()) as usize;
        let count = u32::from_le_bytes(header[16..20].try_into().unwrap()) as usize;
        let kind = match header[20] {
            1 | 2 if cost <= 32768 * 3 && count <= cost => {
                if header[20] == 1 {
                    Category::Text
                } else {
                    Category::Link
                }
            }
            3 if cost <= formats::MAX_DROP_BYTES * 3 / 2 && count <= formats::MAX_FILES => {
                Category::Files
            }
            _ => return Err(bad()),
        };
        let digest = header[21..53].try_into().unwrap();
        let len = u16::from_le_bytes(header[53..55].try_into().unwrap()) as usize;
        let letters = u128::from_le_bytes(header[55..71].try_into().unwrap());
        let (raw, rest) = rest.split_at_checked(len).ok_or_else(bad)?;
        let preview = std::str::from_utf8(raw).map_err(|_| bad())?;
        if id == 0
            || count == 0
            || cost == 0
            || !(10..=formats::MAX_DROP_BYTES + 9 + 8192).contains(&bytes)
            || preview.is_empty()
            || len > PREVIEW_BYTES
            || preview.chars().count() > 110
            || preview.contains(char::is_control)
            || records.len() >= MAX_INDEX
            || records.contains_key(&id)
        {
            return Err(bad());
        }
        let record = Record(Arc::new(Inner {
            id,
            kind,
            count,
            cost,
            preview: preview.into(),
            digest,
            letters: OnceLock::from(letters),
            backing: Mutex::new(Backing::Stored(root.join(format!("{id:016x}.dat")))),
            fault: Fault::new(notify),
        }));
        records.insert(id, (record, bytes));
        data = rest;
    }
    Ok((records, sealed.len()))
}
