//! The V1 .dat file remains the source of truth. Only the small, encrypted
//! summaries in this exact generation of records.bin may be used for display.
use super::*;
mod filter;
mod packing;
pub(super) mod watch;
pub(in crate::clipboard) use filter::SearchMask;
use filter::{PAIR_BYTES, Pairs};
use std::sync::{Mutex, OnceLock};
pub(in crate::clipboard) use watch::Watch;

pub(super) const FILE: &str = "summaries.bin";
const PREVIOUS: &[u8; 8] = b"HLNSUM02";
const MAGIC: &[u8; 8] = b"HLNSUM03";
const HAS_PAIRS: u8 = 0x80;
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
    digest(bytes)
}

fn digest(bytes: &[u8]) -> Option<[u8; 32]> {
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
    pairs: OnceLock<Pairs>,
    backing: Mutex<Backing>,
    fault: Fault,
}

#[cfg(test)]
thread_local! {
    static STORED_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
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
    #[cfg(test)]
    pub(in crate::clipboard) fn take_original_reads() -> usize {
        STORED_READS.replace(0)
    }
    #[cfg(test)]
    pub(super) fn inner_bytes() -> usize {
        std::mem::size_of::<Inner>()
    }
    pub(in crate::clipboard) fn possible(&self, query: &SearchMask) -> bool {
        query.possible(self.0.letters.get(), self.0.pairs.get())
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
        let pairs = OnceLock::new();
        let backing = match path {
            Some(path) => {
                let mask = SearchMask::of(&item.content);
                let _ = letters.set(mask.letters);
                let _ = pairs.set(mask.pairs);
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
            pairs,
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
    // A title replaces control characters with spaces. For short text,
    // reuse the original fingerprint to distinguish literal spaces from
    // substitutions. Never infer full paths from a first-file basename.
    pub(in crate::clipboard) fn complete_preview(&self) -> bool {
        matches!(self.0.kind, Category::Text | Category::Link)
            && self.0.count <= 110
            && self.0.preview.len() == self.0.cost
            && digest(self.0.preview.as_bytes()) == Some(self.0.digest)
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
        let mask = SearchMask::of(original);
        let _ = self.0.letters.set(mask.letters);
        let _ = self.0.pairs.set(mask.pairs);
        if let Ok(mut backing) = self.0.backing.lock() {
            *backing = Backing::Stored(path);
        }
    }
    // Use the narrow text/drop bound even if an original is replaced with
    // another clipboard format. Verify ID, kind and digest before exposing it.
    pub(in crate::clipboard) fn original(&self) -> Result<Content, &'static str> {
        self.read_original().inspect_err(|_| self.0.fault.report())
    }
    pub(in crate::clipboard) fn failed(&self) -> bool {
        self.0.fault.failed()
    }
    fn read_original(&self) -> Result<Content, &'static str> {
        let path = match &*self.0.backing.lock().map_err(|_| UNAVAILABLE)? {
            Backing::Pending(value) => return Ok(value.clone()),
            Backing::Stored(path) => path.clone(),
        };
        #[cfg(test)]
        STORED_READS.set(STORED_READS.get() + 1);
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
        // V2 rows keep the original letter filter until a normal operation
        // verifies the full original. An ordinary later save can persist the
        // upgrade. Never decrypt an entire old archive just to populate pairs.
        self.0.pairs.get_or_init(|| SearchMask::of(&value).pairs);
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
            self.0.push(PAIR_BYTES as u8);
        }
        self.0.extend_from_slice(&entry.id.to_le_bytes());
        self.0.extend_from_slice(&(bytes as u32).to_le_bytes());
        self.0.extend_from_slice(&(entry.cost as u32).to_le_bytes());
        self.0
            .extend_from_slice(&(entry.count as u32).to_le_bytes());
        let pairs = entry.pairs.get();
        self.0.push(if pairs.is_some() {
            kind | HAS_PAIRS
        } else {
            kind
        });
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
        if let Some(words) = pairs {
            for word in words {
                self.0.extend_from_slice(&word.to_le_bytes());
            }
        }
        self.0.extend_from_slice(entry.preview.as_bytes());
    }
    pub(super) fn save(self, root: &Path, index: &[u8]) -> usize {
        let path = root.join(FILE);
        let packed = packing::compress(&self.0);
        let data = packed.as_ref().map_or(self.0.as_slice(), |z| z.as_slice());
        if !self.0.is_empty()
            && let Ok(sealed) = write(&path, data, index)
        {
            return sealed.data().len();
        }
        let _ = fs::remove_file(path);
        0
    }
}

type Records = HashMap<usize, (Record, usize)>;
pub(super) fn load(
    root: &Path,
    index: &[u8],
    notify: &Notify,
    rows: usize,
) -> io::Result<(Records, usize)> {
    let limit = MAGIC.len() + 1 + (HEADER + PAIR_BYTES + PREVIEW_BYTES) * rows.min(MAX_INDEX);
    let (plain, sealed) = read(&root.join(FILE), limit, index)?;
    let unpacked = packing::expand(plain.data(), limit)?;
    let data = unpacked.as_ref().map_or(plain.data(), |z| z.as_slice());
    let (mut data, previous) = if let Some(data) = data.strip_prefix(PREVIOUS) {
        (data, true)
    } else {
        let data = data
            .strip_prefix(MAGIC)
            .and_then(|tail| tail.strip_prefix(&[PAIR_BYTES as u8]))
            .ok_or_else(bad)?;
        (data, false)
    };
    let mut records = HashMap::with_capacity(rows.min(data.len() / HEADER));
    while !data.is_empty() {
        let (header, rest) = data.split_at_checked(HEADER).ok_or_else(bad)?;
        let id = usize::from_le_bytes(header[..8].try_into().unwrap());
        let bytes = u32::from_le_bytes(header[8..12].try_into().unwrap()) as usize;
        let cost = u32::from_le_bytes(header[12..16].try_into().unwrap()) as usize;
        let count = u32::from_le_bytes(header[16..20].try_into().unwrap()) as usize;
        let tag = if previous {
            header[20]
        } else {
            header[20] & !HAS_PAIRS
        };
        let kind = match tag {
            1 | 2 if cost <= 32768 * 3 && count <= cost => {
                if tag == 1 {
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
        let pairs = OnceLock::new();
        let rest = if !previous && header[20] & HAS_PAIRS != 0 {
            let (raw, rest) = rest.split_at_checked(PAIR_BYTES).ok_or_else(bad)?;
            let mut bits = Pairs::default();
            for (word, chunk) in bits.iter_mut().zip(raw.chunks_exact(8)) {
                *word = u64::from_le_bytes(chunk.try_into().unwrap());
            }
            let _ = pairs.set(bits);
            rest
        } else {
            rest
        };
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
            || records.len() >= rows.min(MAX_INDEX)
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
            pairs,
            backing: Mutex::new(Backing::Stored(root.join(format!("{id:016x}.dat")))),
            fault: Fault::new(notify),
        }));
        records.insert(id, (record, bytes));
        data = rest;
    }
    Ok((records, sealed.len()))
}
