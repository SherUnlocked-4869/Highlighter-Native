//! Per-user archive. Each immutable original is protected once. Pin and
//! order changes replace a small protected index, never rewrite all images.
use super::*;
use crate::clipboard::formats;
use async_channel::{Receiver, Sender, bounded};
use highlighter_host::settings::data::clipboard_index;
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::atomic::AtomicBool,
    thread,
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};

mod photos;
mod records;
mod recovery;
mod sources;
#[cfg(test)]
pub(in crate::clipboard) mod samples;
#[cfg(test)]
mod tests;
pub(crate) use photos::Photo;
pub(crate) use records::Record;
pub(in crate::clipboard) use records::SearchMask;
pub(in crate::clipboard) use records::Watch;
pub(super) use records::fingerprint;
use recovery::Fault;

const INDEX: &str = "records.bin";

#[derive(Clone)]
pub(super) struct Notify {
    pending: Arc<AtomicBool>,
    wake: Sender<()>,
}
impl Notify {
    pub(super) fn fault_pending(&self) -> bool {
        self.pending.load(Ordering::Acquire)
    }
}

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn bad() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

struct Blob(CRYPT_INTEGER_BLOB);
impl Blob {
    fn transform(input: &[u8], seal: bool, entropy: &[u8]) -> io::Result<Self> {
        let src = CRYPT_INTEGER_BLOB {
            cbData: input.len().try_into().map_err(|_| bad())?,
            pbData: input.as_ptr().cast_mut(),
        };
        let mut dst = Self(CRYPT_INTEGER_BLOB::default());
        let extra = CRYPT_INTEGER_BLOB {
            cbData: entropy.len().try_into().map_err(|_| bad())?,
            pbData: entropy.as_ptr().cast_mut(),
        };
        let extra: *const CRYPT_INTEGER_BLOB = if entropy.is_empty() { null() } else { &extra };
        let ok = unsafe {
            if seal {
                CryptProtectData(
                    &src,
                    null(),
                    extra,
                    null(),
                    null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut dst.0,
                )
            } else {
                CryptUnprotectData(
                    &src,
                    null_mut(),
                    extra,
                    null(),
                    null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut dst.0,
                )
            }
        };
        if ok == 0 || dst.0.pbData.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(dst)
    }
    fn data(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.0.pbData, self.0.cbData as usize) }
    }
}
impl Drop for Blob {
    fn drop(&mut self) {
        unsafe {
            LocalFree(self.0.pbData.cast());
        }
    }
}
fn read(path: &Path, limit: usize, entropy: &[u8]) -> io::Result<(Blob, Vec<u8>)> {
    let mut encrypted = Vec::new();
    fs::File::open(path)?
        .take(limit as u64 + 8193)
        .read_to_end(&mut encrypted)?;
    if encrypted.len() > limit + 8192 {
        return Err(bad());
    }
    let b = Blob::transform(&encrypted, false, entropy)?;
    if b.data().len() > limit {
        return Err(bad());
    }
    Ok((b, encrypted))
}
fn write(path: &Path, data: &[u8], entropy: &[u8]) -> io::Result<Blob> {
    let blob = Blob::transform(data, true, entropy)?;
    let stage = path.with_extension(format!("{}.pending", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&stage)?;
    let written = file.write_all(blob.data()).and_then(|_| file.sync_all());
    drop(file);
    let result = written.and_then(|_| fs::rename(&stage, path));
    if result.is_err() {
        let _ = fs::remove_file(stage);
    }
    result.map(|_| blob)
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Meta {
    id: usize,
    stamp: u64,
    pinned: bool,
    source: Option<Arc<str>>,
}
impl Meta {
    fn append(&self, index: &mut Vec<u8>, isolated: bool) {
        index.extend_from_slice(&self.id.to_le_bytes());
        index.extend_from_slice(&self.stamp.to_le_bytes());
        index.push(self.pinned as u8 | (isolated as u8) << 1);
    }
    // Compare by reference. Creating two temporary Meta values per record
    // would increment and decrement every shared source name twice.
    fn unchanged<'a>(mut entries: impl Iterator<Item = &'a Item>, last: &[Self]) -> bool {
        let mut prior = last.iter();
        entries.all(|item| {
            prior.next().is_some_and(|m| {
                m.id == item.id
                    && m.stamp == item.recorded
                    && m.pinned == item.pinned
                    && m.source == item.source
            })
        }) && prior.next().is_none()
    }
    fn of(item: &Item) -> Self {
        Self {
            id: item.id,
            stamp: item.recorded,
            pinned: item.pinned,
            source: item.source.clone(),
        }
    }
    fn path(&self, root: &Path) -> PathBuf {
        root.join(format!("{:016x}.dat", self.id))
    }
    fn save(&self, root: &Path, payload: &Content) -> io::Result<usize> {
        let mut record = Vec::new();
        record.extend_from_slice(&self.id.to_le_bytes());
        match payload {
            Content::Saved(text) => {
                let original = text.original().map_err(|_| bad())?;
                let bytes = self.save(root, &original)?;
                text.committed(self.path(root), &original);
                return Ok(bytes);
            }
            Content::Text(t) => {
                record.push(1);
                record.extend_from_slice(t.as_bytes());
            }
            Content::Files(paths) => {
                record.push(2);
                record.extend_from_slice(&formats::write_files(paths).map_err(|_| bad())?);
            }
            Content::Image(_) | Content::Archived(_) => {
                let img = payload.original().map_err(|_| bad())?;
                record.push(3);
                record.resize(9 + img.dib_size(), 0);
                img.write_dib(&mut record[9..]);
            }
        }
        Ok(write(&self.path(root), &record, &[])?.data().len())
    }
    fn load(&self, root: &Path) -> io::Result<(Item, usize)> {
        let (blob, encrypted) = read(&self.path(root), formats::MAX_DIB_BYTES + 9, &[])?;
        let bytes_on_disk = encrypted.len();
        drop(encrypted);
        let data = blob.data();
        if data.len() < 10 || data[..8] != self.id.to_le_bytes() {
            return Err(bad());
        }
        let bytes = &data[9..];
        let content = match data[8] {
            1 if bytes.len() <= 3 * 32768 => {
                let text = std::str::from_utf8(bytes).map_err(|_| bad())?;
                if text.contains('\0') || text.encode_utf16().count() > 32768 {
                    return Err(bad());
                }
                Content::Text(text.to_owned())
            }
            2 => Content::Files(formats::read_files(bytes).map_err(|_| bad())?),
            3 => Content::Image(Bitmap::from_dib(bytes).map_err(|_| bad())?),
            _ => return Err(bad()),
        };
        Ok((self.item(content)?, bytes_on_disk))
    }
    fn item(&self, content: Content) -> io::Result<Item> {
        let mut item = Item::new(content).map_err(|_| bad())?;
        item.id = self.id;
        item.pinned = self.pinned;
        item.recorded = self.stamp;
        item.source = self.source.clone();
        Ok(item)
    }
}

struct Batch {
    receipt: Option<Sender<bool>>,
    next: usize,
    tile_budget: usize,
    items: Vec<(Meta, Content)>,
    isolated: Vec<Meta>,
}
struct Archive {
    root: PathBuf,
    root_id: Option<records::watch::Root>,
    generation: Option<Vec<u8>>,
    sources: sources::State,
    held: HashSet<usize>,
    files: HashMap<usize, usize>,
    cache: photos::Cache,
}
impl Archive {
    // If the root went away, was replaced or the index became unreadable,
    // never publish this session's view over another generation.
    fn check_generation(&self) -> io::Result<()> {
        if self.root_id.is_some() && records::watch::identity(&self.root) != self.root_id {
            return Err(bad());
        }
        let index = self.root.join(INDEX);
        match &self.generation {
            Some(expected) => {
                let mut bytes = Vec::with_capacity(expected.len());
                fs::File::open(index)?
                    .take(expected.len() as u64 + 1)
                    .read_to_end(&mut bytes)?;
                if &bytes != expected {
                    return Err(bad());
                }
            }
            None if index.try_exists()? => return Err(bad()),
            None => {}
        }
        Ok(())
    }

    fn save(&mut self, batch: Batch) -> io::Result<usize> {
        let _directory = records::watch::hold_for_save(&self.root)?;
        self.check_generation()?;
        // Reserve a valid empty generation before writing the very first
        // original. A crash must not leave an ambiguous, indexless library.
        if self.generation.is_none() {
            clipboard_index::ensure_empty(&self.root)?;
            let mut empty = clipboard_index::V1.to_vec();
            empty.extend_from_slice(&batch.next.to_le_bytes());
            self.generation = Some(write(&self.root.join(INDEX), &empty, &[])?.data().to_vec());
        }
        self.cache.trim(
            &self.root,
            batch.tile_budget,
            batch.items.iter().rev().map(|(meta, _)| meta.id),
        );
        let mut index = if batch.isolated.is_empty() {
            clipboard_index::V1
        } else {
            clipboard_index::V2
        }
        .to_vec();
        let mut records = records::Table::default();
        let mut sources = sources::Names::default();
        index.extend_from_slice(&batch.next.to_le_bytes());
        let mut current = HashSet::new();
        for (meta, payload) in batch.items {
            if self.held.remove(&meta.id) {
                self.files.insert(meta.id, meta.size(&self.root));
                let _ = self.cache.remove(&self.root, meta.id);
            }
            if !self.files.contains_key(&meta.id) {
                if meta.path(&self.root).try_exists()? {
                    return Err(io::ErrorKind::AlreadyExists.into());
                }
                let bytes = meta.save(&self.root, &payload)?;
                self.files.insert(meta.id, bytes);
            }
            if let Content::Archived(photo) = &payload
                && (photo.pending() || !self.cache.contains(meta.id))
            {
                self.cache.store(
                    meta.path(&self.root),
                    photo,
                    self.files[&meta.id],
                    batch.tile_budget,
                );
            }
            if let Content::Saved(record) = &payload {
                records.append(record, self.files[&meta.id]);
            }
            meta.append(&mut index, false);
            sources.append(&meta);
            current.insert(meta.id);
        }
        // One sealed, synced stage contains both sets. A crash before rename
        // leaves the prior index authoritative. Cleanup runs only after rename.
        for meta in &batch.isolated {
            meta.append(&mut index, true);
            sources.append(meta);
            self.held.insert(meta.id);
            current.insert(meta.id);
        }
        clipboard_index::decode(&index)?;
        self.check_generation()?;
        let committed = write(&self.root.join(INDEX), &index, &[])?;
        self.generation = Some(committed.data().to_vec());
        let source_bytes = self.sources.save(sources, &self.root, committed.data());
        let record_bytes = records.save(&self.root, committed.data());
        let mut failed = false;
        self.files.retain(|id, _| {
            if current.contains(id) {
                return true;
            }
            let tile_failed = self.cache.remove(&self.root, *id).is_err();
            failed |= tile_failed;
            let path = self.root.join(format!("{id:016x}.dat"));
            match fs::remove_file(path) {
                Ok(()) => tile_failed,
                Err(e) if e.kind() == io::ErrorKind::NotFound => tile_failed,
                Err(_) => {
                    failed = true;
                    true
                }
            }
        });
        let table = self.cache.save(&self.root, committed.data(), &current);
        if failed {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(committed.data().len()
            + source_bytes?
            + record_bytes
            + self.files.values().sum::<usize>()
            + table
            + self.cache.size())
    }
}

enum Operation {
    Write(Batch),
    Verify(Sender<bool>),
}

// A filtered deletion must never evict a queued save or run against the
// replacement of an archive that happens to have the same rows and IDs.
pub(in crate::clipboard) struct Verification {
    root: PathBuf,
    tx: Sender<Operation>,
}
impl Verification {
    pub(in crate::clipboard) fn check(self, configured: &Path) -> Option<Watch> {
        if configured != self.root {
            return None;
        }
        let watch = Watch::directory(self.root)?;
        let (tx, rx) = bounded(1);
        self.tx.try_send(Operation::Verify(tx)).ok()?;
        (rx.recv_blocking().ok()? && watch.unchanged()).then_some(watch)
    }
}

pub(in crate::clipboard) struct Writer {
    root: PathBuf,
    tx: Sender<Operation>,
    last: Vec<Meta>,
    isolated: Vec<Meta>,
    tile_budget: usize,
    worker: Option<thread::JoinHandle<()>>,
}
impl Drop for Writer {
    fn drop(&mut self) {
        self.tx.close();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
impl Writer {
    pub(in crate::clipboard) fn verification(&self) -> Verification {
        Verification { root: self.root.clone(), tx: self.tx.clone() }
    }
    pub(in crate::clipboard) fn isolation_changed(&self, h: &History) -> bool {
        self.isolated != h.isolated
    }
    pub(in crate::clipboard) fn flush(&mut self, h: &History) -> Receiver<bool> {
        let (tx, rx) = bounded(1);
        self.enqueue(h, Some(tx));
        rx
    }
    pub(in crate::clipboard) fn queue(&mut self, h: &History) {
        self.enqueue(h, None);
    }
    fn enqueue(&mut self, h: &History, receipt: Option<Sender<bool>>) {
        let entries = || h.items.iter().filter(|item| item.recorded != 0);
        let tile_budget = h.storage.thumbnails_mib << 20;
        if receipt.is_none()
            && h.disk.load(Ordering::Relaxed) != usize::MAX
            && self.tile_budget == tile_budget
            && self.isolated == h.isolated
            && Meta::unchanged(entries(), &self.last)
        {
            return;
        }
        self.tile_budget = tile_budget;
        self.isolated.clone_from(&h.isolated);
        self.last = entries().map(Meta::of).collect();
        let items = entries()
            .map(|item| (Meta::of(item), item.content.clone()))
            .collect();
        let _ = self.tx.force_send(Operation::Write(Batch {
            receipt,
            next: h.next,
            tile_budget,
            items,
            isolated: h.isolated.clone(),
        }));
    }
}
pub(in crate::clipboard) struct Loaded(pub History, pub Writer, pub Receiver<()>);
pub(in crate::clipboard) fn load() -> io::Result<Loaded> {
    let root = highlighter_host::settings::data_root()?.join("History-v1");
    let policy = highlighter_host::home::ClipboardPolicy::load().map_err(|_| bad())?;
    open(root, policy.limits, policy.storage)
}
fn open(root: PathBuf, limits: ClipboardLimits, storage: ClipboardStorage) -> io::Result<Loaded> {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    fs::create_dir_all(&root)?;
    if fs::symlink_metadata(&root)?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(bad());
    }
    let (wake, failures) = bounded(1);
    let notify = Notify {
        wake,
        pending: Arc::default(),
    };
    let mut h = History {
        limits,
        storage,
        notify: Some(notify.clone()),
        ..History::default()
    };
    let mut archive = Archive {
        root: root.clone(),
        root_id: records::watch::identity(&root),
        generation: None,
        sources: sources::State::new(h.sources_unavailable.clone()),
        held: HashSet::new(),
        files: HashMap::new(),
        cache: photos::Cache::default(),
    };
    let mut last = Vec::new();
    let mut isolated = Vec::new();
    let path = root.join(INDEX);
    if path.try_exists()? {
        let (blob, encrypted) = read(&path, clipboard_index::MAX_BYTES, &[])?;
        let (next, rows) = clipboard_index::decode(blob.data())?;
        archive.files.reserve(rows.len());
        last.reserve(rows.len());
        h.items.reserve(rows.len().min(limits.ordinary));
        // Interrupted writes may have created originals beyond the last
        // committed ID. Reserve their IDs without opening those files.
        h.next = next;
        for entry in fs::read_dir(&root)? {
            let file = entry?.file_name();
            if let Some(name) = file.to_str()
                && name.len() == 20
                && name.is_ascii()
                && name[16..].eq_ignore_ascii_case(".dat")
                && let Ok(id) = usize::from_str_radix(&name[..16], 16)
                && id <= usize::MAX / 2
            {
                h.next = h.next.max(id);
            }
        }
        let now = now();
        let (mut names, source_bytes) = archive.sources.load(&root, &encrypted);
        let (cache, mut table) = photos::Cache::load(&root, &encrypted).unwrap_or_default();
        let (mut summaries, mut summary_bytes) =
            records::load(&root, &encrypted, &notify, rows.len()).unwrap_or_default();
        let mut rebuild_summaries = false;
        archive.cache = cache;
        let mut migrated = false;
        let mut resident = 0;
        let mut ordinary = 0;
        for row in rows {
            let clipboard_index::Row {
                id,
                stamp,
                pinned,
                isolated: held,
            } = row;
            archive.files.insert(id, 0);
            let meta = Meta {
                id,
                stamp,
                pinned,
                source: names.remove(&(id, stamp)),
            };
            if held {
                archive.held.insert(id);
                archive.files.insert(id, meta.size(&root));
                isolated.push(meta.clone());
                h.isolated.push(meta);
                continue;
            }
            last.push(meta);
            let meta = last.last().unwrap();
            if !meta.pinned
                && (now.saturating_sub(stamp) >= limits.days * 86400 || ordinary >= limits.ordinary)
            {
                continue;
            }
            let (mut item, bytes) = match archive.cache.get(&root, meta, &notify) {
                Some((content, bytes)) => (meta.item(content)?, bytes),
                None if summaries.contains_key(&id) => {
                    let (record, bytes) = summaries.remove(&id).ok_or_else(bad)?;
                    (meta.item(Content::Saved(record))?, bytes)
                }
                None => match meta.load(&root) {
                    Ok(value) => value,
                    Err(_) => {
                        archive.files.insert(id, meta.size(&root));
                        h.isolated.push(meta.clone());
                        continue;
                    }
                },
            };
            // Legacy V1 records are decoded one by one and immediately shed
            // their payload. Repairing the optional summary never rewrites V1.
            if matches!(item.content, Content::Text(_) | Content::Files(_)) {
                Record::offload(&mut item, Some(meta.path(&root)), &notify).ok_or_else(bad)?;
                rebuild_summaries = true;
            }
            // A pre-cache V1 archive is migrated one image at a time on the
            // inbox worker. Neither records.bin nor its originals are rewritten.
            if let Content::Image(image) = &item.content
                && let Some(photo) = Photo::new(id, image, &notify)
            {
                archive.cache.store(
                    meta.path(&root),
                    &photo,
                    bytes,
                    h.storage.thumbnails_mib << 20,
                );
                item = meta.item(Content::Archived(photo))?;
                migrated = true;
            }
            archive.files.insert(id, bytes);
            let image = item.thumbnail.is_some();
            if image && item.resident() {
                resident += item.cost;
                if resident > MAX_PIXELS {
                    return Err(bad());
                }
            }
            let used = h.used(image);
            *used += item.cost;
            ordinary += usize::from(!meta.pinned);
            h.items.push(item);
        }
        if !names.is_empty() {
            // Every stored name must identify a row in this generation.
            archive.sources.invalidate();
        }
        archive.generation = Some(encrypted.clone());
        if h.isolated != isolated {
            archive.check_generation()?;
        }
        if rebuild_summaries || summary_bytes == 0 && root.join(records::FILE).exists() {
            let mut table = records::Table::default();
            for item in &h.items {
                if let Content::Saved(record) = &item.content {
                    table.append(record, archive.files[&item.id]);
                }
            }
            summary_bytes = table.save(&root, &encrypted);
        }
        if table == 0 && (migrated || root.join("pictures.bin").exists()) {
            archive.cache.discard_orphans(&root);
        }
        migrated |= archive.cache.trim(
            &root,
            h.storage.thumbnails_mib << 20,
            last.iter().rev().map(|meta| meta.id),
        );
        if migrated {
            let keep = archive.files.keys().copied().collect();
            table = archive.cache.save(&root, &encrypted, &keep);
        }
        h.disk.store(
            encrypted.len()
                + source_bytes
                + archive.files.values().sum::<usize>()
                + table
                + summary_bytes
                + archive.cache.size(),
            Ordering::Relaxed,
        );
    } else {
        clipboard_index::ensure_empty(&root)?;
    }
    h.apply_limits(limits);
    let disk = h.disk.clone();
    let (tx, rx) = bounded::<Operation>(1);
    let worker = thread::Builder::new()
        .name("clipboard-store".into())
        .spawn(move || {
            while let Ok(op) = rx.recv_blocking() {
                let mut batch = match op {
                    Operation::Write(batch) => batch,
                    Operation::Verify(reply) => {
                        let valid = archive.root_id.is_some() && archive.check_generation().is_ok();
                        if valid {
                            // Only source-scoped cleanup needs this companion.
                            // Publish a fault before the UI rechecks its scope.
                            archive.sources.check(&archive.root);
                        }
                        let _ = reply.try_send(valid);
                        continue;
                    }
                };
                let receipt = batch.receipt.take();
                let result = archive.save(batch);
                let saved = result.is_ok();
                let previous = disk.swap(result.unwrap_or(usize::MAX), Ordering::Relaxed);
                if let Some(tx) = receipt {
                    let _ = tx.try_send(saved);
                }
                if !saved || previous == usize::MAX {
                    let _ = notify.wake.try_send(());
                }
            }
        })?;
    let mut writer = Writer {
        root,
        tx,
        last,
        isolated,
        tile_budget: h.storage.thumbnails_mib << 20,
        worker: Some(worker),
    };
    writer.queue(&h);
    Ok(Loaded(h, writer, failures))
}
