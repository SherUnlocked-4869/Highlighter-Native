//! The V1 originals stay immutable. An optional DPAPI table describes images
//! in one exact encrypted index. A separate small tile never serves as the
//! original for copy, OCR, pinning or duplicate comparison.
use super::*;
use std::sync::Mutex;

const TABLE: &str = "pictures.bin";
const MAGIC: &[u8; 8] = b"HLNPIC01";
const ROW: usize = 8 + 4 + 4 + 32 + 8 + 8;
const TILE: u32 = 192;
const MAX_TILE: usize = 40 + (TILE * TILE * 4) as usize;
const UNAVAILABLE: &str = "无法读取原图，记录已保留";

#[derive(Clone, Copy)]
struct Identity {
    width: u32,
    height: u32,
    digest: [u8; 32],
}
impl Identity {
    fn matches(&self, image: &Bitmap) -> bool {
        self.width == image.width()
            && self.height == image.height()
            && image.digest == Some(self.digest)
    }
}
enum Backing {
    Pending(Bitmap),
    Stored(PathBuf, bool),
}

#[derive(Clone)]
pub(crate) struct Photo {
    id: usize,
    key: Identity,
    backing: Arc<Mutex<Backing>>,
    pub(super) fault: Fault,
}
impl PartialEq for Photo {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.backing, &other.backing)
    }
}
impl Eq for Photo {}

impl Photo {
    fn tile_key(&self) -> [u8; 48] {
        let mut key = [0; 48];
        key[..8].copy_from_slice(&self.id.to_le_bytes());
        key[8..12].copy_from_slice(&self.key.width.to_le_bytes());
        key[12..16].copy_from_slice(&self.key.height.to_le_bytes());
        key[16..].copy_from_slice(&self.key.digest);
        key
    }
    pub(in crate::clipboard::history) fn new(
        id: usize,
        image: &Bitmap,
        notify: &Notify,
    ) -> Option<Self> {
        let key = Identity {
            width: image.width(),
            height: image.height(),
            digest: image.digest?,
        };
        Some(Self {
            id,
            key,
            backing: Arc::new(Mutex::new(Backing::Pending(image.clone()))),
            fault: Fault::new(notify),
        })
    }
    pub(in crate::clipboard) fn size(&self) -> (u32, u32) {
        (self.key.width, self.key.height)
    }
    pub(super) fn stored(
        id: usize,
        image: &Bitmap,
        path: PathBuf,
        notify: &Notify,
    ) -> Option<Self> {
        let photo = Self::new(id, image, notify)?;
        *photo.backing.lock().ok()? = Backing::Stored(path, false);
        Some(photo)
    }
    pub(in crate::clipboard) fn candidate(&self, image: &Bitmap) -> bool {
        self.key.matches(image)
    }
    pub(in crate::clipboard) fn pending(&self) -> bool {
        self.backing
            .lock()
            .map_or(true, |s| matches!(*s, Backing::Pending(_)))
    }
    pub(in crate::clipboard) fn original(&self) -> Result<Bitmap, &'static str> {
        self.read_original().inspect_err(|_| self.fault.report())
    }
    fn read_original(&self) -> Result<Bitmap, &'static str> {
        let path = match &*self.backing.lock().map_err(|_| UNAVAILABLE)? {
            Backing::Pending(image) => return Ok(image.clone()),
            Backing::Stored(path, _) => path.clone(),
        };
        let (blob, encrypted) =
            read(&path, formats::MAX_DIB_BYTES + 9, &[]).map_err(|_| UNAVAILABLE)?;
        drop(encrypted);
        let data = blob.data();
        if data.len() < 10 || data[..8] != self.id.to_le_bytes() || data[8] != 3 {
            return Err(UNAVAILABLE);
        }
        let image = Bitmap::from_dib(&data[9..]).map_err(|_| UNAVAILABLE)?;
        self.key.matches(&image).then_some(image).ok_or(UNAVAILABLE)
    }
    pub(in crate::clipboard) fn tile(&self, edge: u32) -> Option<Arc<RenderImage>> {
        let cached = match &*self.backing.lock().ok()? {
            Backing::Stored(path, true) => Some(path.with_extension("thumb")),
            _ => None,
        };
        if let Some(path) = cached
            && let Ok((blob, _)) = read(&path, MAX_TILE, &self.tile_key())
            && let Ok(image) = Bitmap::from_dib(blob.data())
            && image.width().max(image.height()) <= TILE
        {
            return Some(scaled(&image, edge));
        }
        self.original().ok().map(|image| scaled(&image, edge))
    }
}

#[derive(Clone, Copy)]
struct Entry {
    key: Identity,
    bytes: usize,
    thumbnail: usize,
}

#[derive(Default)]
pub(super) struct Cache {
    entries: HashMap<usize, Entry>,
    bytes: usize,
}
impl Cache {
    pub(super) fn contains(&self, id: usize) -> bool {
        self.entries.contains_key(&id)
    }
    pub(super) fn load(root: &Path, index: &[u8]) -> io::Result<(Self, usize)> {
        let (blob, encrypted) = read(&root.join(TABLE), 8 + ROW * MAX_INDEX, index)?;
        let data = blob.data().strip_prefix(MAGIC).ok_or_else(bad)?;
        if data.len() % ROW != 0 {
            return Err(bad());
        }
        let mut cache = Self::default();
        for row in data.chunks_exact(ROW) {
            let id = usize::from_le_bytes(row[..8].try_into().unwrap());
            let key = Identity {
                width: u32::from_le_bytes(row[8..12].try_into().unwrap()),
                height: u32::from_le_bytes(row[12..16].try_into().unwrap()),
                digest: row[16..48].try_into().unwrap(),
            };
            let bytes = usize::from_le_bytes(row[48..56].try_into().unwrap());
            let thumbnail = usize::from_le_bytes(row[56..64].try_into().unwrap());
            let pixels = u64::from(key.width) * u64::from(key.height);
            if id == 0
                || pixels == 0
                || pixels > 9_000_000
                || bytes > formats::MAX_DIB_BYTES + 9 + 8192
                || bytes < 49 + pixels as usize * 4
                || thumbnail > MAX_TILE + 8192
                || cache
                    .entries
                    .insert(
                        id,
                        Entry {
                            key,
                            bytes,
                            thumbnail,
                        },
                    )
                    .is_some()
            {
                return Err(bad());
            }
            cache.bytes += thumbnail;
        }
        Ok((cache, encrypted.len()))
    }
    pub(super) fn size(&self) -> usize {
        self.bytes
    }
    // On rollback the previous application knows only the original records.
    // Restrict cleanup to this cache's canonical filenames and absent IDs.
    pub(super) fn discard_orphans(&self, root: &Path) {
        let Ok(files) = fs::read_dir(root) else {
            return;
        };
        for file in files.flatten() {
            let name = file.file_name();
            let Some(hex) = name.to_str().and_then(|n| n.strip_suffix(".thumb")) else {
                continue;
            };
            if hex.len() == 16
                && hex
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                && let Ok(id) = usize::from_str_radix(hex, 16)
                && !self.entries.contains_key(&id)
            {
                let _ = fs::remove_file(file.path());
            }
        }
        if self.entries.is_empty() {
            let _ = fs::remove_file(root.join(TABLE));
        }
    }
    pub(super) fn trim(
        &mut self,
        root: &Path,
        budget: usize,
        oldest: impl Iterator<Item = usize>,
    ) -> bool {
        let initial = self.bytes;
        for id in oldest {
            if self.bytes <= budget {
                break;
            }
            if let Some(entry) = self.entries.get_mut(&id)
                && entry.thumbnail != 0
            {
                let path = root.join(format!("{id:016x}.thumb"));
                if let Err(e) = fs::remove_file(path)
                    && e.kind() != io::ErrorKind::NotFound
                {
                    continue;
                }
                self.bytes -= std::mem::take(&mut entry.thumbnail);
            }
        }
        initial != self.bytes
    }
    pub(super) fn get(
        &self,
        root: &Path,
        meta: &Meta,
        notify: &Notify,
    ) -> Option<(Content, usize)> {
        let e = self.entries.get(&meta.id)?;
        let path = meta.path(root);
        Some((
            Content::Archived(Photo {
                id: meta.id,
                key: e.key,
                backing: Arc::new(Mutex::new(Backing::Stored(path, e.thumbnail > 0))),
                fault: Fault::new(notify),
            }),
            e.bytes,
        ))
    }
    // Called on the existing archive worker, once per new original. Do not
    // hold the backing lock over any filesystem or DPAPI operation.
    pub(super) fn store(&mut self, path: PathBuf, photo: &Photo, bytes: usize, budget: usize) {
        let Ok(image) = photo.original() else { return };
        let tile = image.reduced(TILE);
        let mut thumbnail = 0;
        let cache_path = path.with_extension("thumb");
        if self.bytes + tile.dib_size() + 1024 <= budget {
            let mut data = vec![0; tile.dib_size()];
            tile.write_dib(&mut data);
            if let Ok(blob) = write(&cache_path, &data, &photo.tile_key()) {
                thumbnail = blob.data().len();
            }
        }
        if thumbnail == 0 {
            let _ = fs::remove_file(cache_path);
        }
        self.bytes += thumbnail;
        self.entries.insert(
            photo.id,
            Entry {
                key: photo.key,
                bytes,
                thumbnail,
            },
        );
        if let Ok(mut backing) = photo.backing.lock() {
            *backing = Backing::Stored(path, thumbnail > 0);
        }
    }
    pub(super) fn remove(&mut self, root: &Path, id: usize) -> io::Result<()> {
        if !self.entries.contains_key(&id) {
            return Ok(());
        }
        let path = root.join(format!("{id:016x}.thumb"));
        if let Err(e) = fs::remove_file(path)
            && e.kind() != io::ErrorKind::NotFound
        {
            return Err(e);
        }
        if let Some(e) = self.entries.remove(&id) {
            self.bytes -= e.thumbnail;
        }
        Ok(())
    }
    pub(super) fn save(&self, root: &Path, index: &[u8], keep: &HashSet<usize>) -> usize {
        let file = root.join(TABLE);
        let mut data = MAGIC.to_vec();
        for (&id, e) in &self.entries {
            if !keep.contains(&id) {
                continue;
            }
            data.extend_from_slice(&id.to_le_bytes());
            data.extend_from_slice(&e.key.width.to_le_bytes());
            data.extend_from_slice(&e.key.height.to_le_bytes());
            data.extend_from_slice(&e.key.digest);
            data.extend_from_slice(&e.bytes.to_le_bytes());
            data.extend_from_slice(&e.thumbnail.to_le_bytes());
        }
        if data.len() > MAGIC.len()
            && let Ok(blob) = write(&file, &data, index)
        {
            return blob.data().len();
        }
        let _ = fs::remove_file(file);
        0
    }
}
