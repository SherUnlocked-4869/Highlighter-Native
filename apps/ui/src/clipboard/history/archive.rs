//! Per-user archive. Each immutable original is protected once. Pin and
//! order changes replace a small protected index, never rewrite all images.
use super::*;
use crate::clipboard::formats;
use async_channel::{Receiver, Sender, bounded};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    thread,
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};

const MAGIC: &[u8; 8] = b"HLNCLP01";
const INDEX: &str = "records.bin";
mod photos;
mod records;
mod sources;
pub(crate) use photos::Photo;
pub(crate) use records::Record;
pub(super) use records::fingerprint;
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
struct Meta {
    id: usize,
    stamp: u64,
    pinned: bool,
    source: Option<Arc<str>>,
}
impl Meta {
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
                Content::Text(std::str::from_utf8(bytes).map_err(|_| bad())?.to_owned())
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
}
struct Archive {
    root: PathBuf,
    files: HashMap<usize, usize>,
    cache: photos::Cache,
}
impl Archive {
    fn save(&mut self, batch: Batch) -> io::Result<usize> {
        fs::create_dir_all(&self.root)?;
        self.cache.trim(
            &self.root,
            batch.tile_budget,
            batch.items.iter().rev().map(|(meta, _)| meta.id),
        );
        let mut index = MAGIC.to_vec();
        let mut records = records::Table::default();
        let mut sources = sources::Names::default();
        index.extend_from_slice(&batch.next.to_le_bytes());
        let mut current = HashSet::new();
        for (meta, payload) in batch.items {
            if !self.files.contains_key(&meta.id) {
                let bytes = meta.save(&self.root, &payload)?;
                self.files.insert(meta.id, bytes);
                if let Content::Archived(photo) = &payload {
                    self.cache
                        .store(meta.path(&self.root), photo, bytes, batch.tile_budget);
                }
            }
            if let Content::Saved(record) = &payload {
                records.append(record, self.files[&meta.id]);
            }
            index.extend_from_slice(&meta.id.to_le_bytes());
            index.extend_from_slice(&meta.stamp.to_le_bytes());
            index.push(meta.pinned as u8);
            sources.append(&meta);
            current.insert(meta.id);
        }
        let committed = write(&self.root.join(INDEX), &index, &[])?;
        let source_bytes = sources.save(&self.root, committed.data());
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

pub(in crate::clipboard) struct Writer {
    tx: Sender<Batch>,
    last: Vec<Meta>,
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
            && entries().map(Meta::of).eq(self.last.iter().cloned())
        {
            return;
        }
        self.tile_budget = tile_budget;
        self.last = entries().map(Meta::of).collect();
        let items = entries()
            .map(|item| (Meta::of(item), item.content.clone()))
            .collect();
        let _ = self.tx.force_send(Batch {
            receipt,
            next: h.next,
            tile_budget,
            items,
        });
    }
}
pub(in crate::clipboard) struct Loaded(pub History, pub Writer, pub Receiver<()>);
pub(in crate::clipboard) fn load() -> io::Result<Loaded> {
    let root = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or_else(bad)?)
        .join("Highlighter-Native")
        .join("History-v1");
    let policy = highlighter_host::home::ClipboardPolicy::load().map_err(|_| bad())?;
    let limits = policy.limits;
    let mut h = History {
        limits,
        storage: policy.storage,
        ..History::default()
    };
    let mut archive = Archive {
        root: root.clone(),
        files: HashMap::new(),
        cache: photos::Cache::default(),
    };
    let mut last = Vec::new();
    let path = root.join(INDEX);
    if path.try_exists()? {
        let (blob, encrypted) = read(&path, 16 + MAX_INDEX * 17, &[])?;
        let data = blob.data();
        if data.len() < 16 || data[..8] != *MAGIC || (data.len() - 16) % 17 != 0 {
            return Err(bad());
        }
        h.next = usize::from_le_bytes(data[8..16].try_into().unwrap());
        if h.next > usize::MAX / 2 {
            return Err(bad());
        }
        let now = now();
        let (mut names, source_bytes) = sources::load(&root, &encrypted).unwrap_or_default();
        let (cache, mut table) = photos::Cache::load(&root, &encrypted).unwrap_or_default();
        let (mut summaries, mut summary_bytes) =
            records::load(&root, &encrypted).unwrap_or_default();
        let mut rebuild_summaries = false;
        archive.cache = cache;
        let mut migrated = false;
        let mut resident = 0;
        let mut ordinary = 0;
        for row in data[16..].chunks_exact(17) {
            let id = usize::from_le_bytes(row[..8].try_into().unwrap());
            let stamp = u64::from_le_bytes(row[8..16].try_into().unwrap());
            if id == 0 || id > h.next || row[16] > 1 || archive.files.insert(id, 0).is_some() {
                return Err(bad());
            }
            let meta = Meta {
                id,
                stamp,
                pinned: row[16] == 1,
                source: names.remove(&(id, stamp)),
            };
            last.push(meta);
            let meta = last.last().unwrap();
            if !meta.pinned {
                if now.saturating_sub(stamp) >= limits.days * 86400 || ordinary >= limits.ordinary {
                    continue;
                }
                ordinary += 1;
            }
            let (mut item, bytes) = match archive.cache.get(&root, meta) {
                Some((content, bytes)) => (meta.item(content)?, bytes),
                None if summaries.contains_key(&id) => {
                    let (record, bytes) = summaries.remove(&id).ok_or_else(bad)?;
                    (meta.item(Content::Saved(record))?, bytes)
                }
                None => meta.load(&root)?,
            };
            // Legacy V1 records are decoded one by one and immediately shed
            // their payload. Repairing the optional summary never rewrites V1.
            if matches!(item.content, Content::Text(_) | Content::Files(_)) {
                Record::offload(&mut item, Some(meta.path(&root))).ok_or_else(bad)?;
                rebuild_summaries = true;
            }
            // A pre-cache V1 archive is migrated one image at a time on the
            // inbox worker. Neither records.bin nor its originals are rewritten.
            if let Content::Image(image) = &item.content
                && let Some(photo) = Photo::new(id, image)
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
            h.items.push(item);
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
        if root.join("pictures.bin").exists() {
            archive.cache.discard_orphans(&root);
        }
        let _ = fs::remove_file(root.join(records::FILE));
    }
    // Rollback builds write only records.bin. A missing or stale source file
    // must not prevent loading the verified originals or their pin state.
    if !h.items.iter().any(|item| item.source.is_some()) {
        let _ = sources::remove(&root);
    }
    h.apply_limits(limits);
    let disk = h.disk.clone();
    let (tx, rx) = bounded::<Batch>(1);
    let (notify, failures) = bounded(1);
    let worker = thread::Builder::new()
        .name("clipboard-store".into())
        .spawn(move || {
            while let Ok(mut batch) = rx.recv_blocking() {
                let receipt = batch.receipt.take();
                let result = archive.save(batch);
                let saved = result.is_ok();
                disk.store(result.unwrap_or(usize::MAX), Ordering::Relaxed);
                if let Some(tx) = receipt {
                    let _ = tx.try_send(saved);
                }
                if !saved {
                    let _ = notify.try_send(());
                }
            }
        })?;
    let mut writer = Writer {
        tx,
        last,
        tile_budget: h.storage.thumbnails_mib << 20,
        worker: Some(worker),
    };
    writer.queue(&h);
    Ok(Loaded(h, writer, failures))
}
