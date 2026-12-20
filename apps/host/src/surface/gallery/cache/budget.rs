//! Reuse directory metadata between publications. No scan on a hit and
//! no per-hit timestamp writes. The WebP and header share a single file.
use super::*;
use std::collections::VecDeque;

const BYTES: u64 = 64 * 1024 * 1024;
const FILES: usize = 1_000;
static LAST: Mutex<Option<Budget>> = Mutex::new(None);

struct Budget {
    dir: Identity,
    prefix: String,
    total: u64,
    oldest: VecDeque<(String, u64)>,
}

fn charge(len: u64) -> u64 {
    len.clamp(1, BYTES + 1).next_multiple_of(4096)
}

impl Budget {
    fn scan(path: &Path, prefix: &str, dir: Identity) -> io::Result<Self> {
        let mut total = 0;
        let mut entries = vec![];
        for (n, entry) in fs::read_dir(path)?.enumerate() {
            if n >= FILES * 2 {
                // Foreign or pathological directory. Don't spend unbounded
                // time or memory trying to repair a disposable cache.
                return Err(io::ErrorKind::InvalidData.into());
            }
            let entry = entry?;
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|name| name.strip_suffix(".hnp")) else {
                continue;
            };
            if !valid(prefix, id) {
                continue;
            }
            let m = entry.metadata()?;
            if !m.is_file() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                continue;
            }
            let bytes = charge(m.len());
            total += bytes;
            entries.push((m.last_write_time(), (id.to_owned(), bytes)));
        }
        entries.sort_unstable_by_key(|e| e.0);
        Ok(Self {
            dir,
            prefix: prefix.to_owned(),
            total,
            oldest: entries.into_iter().map(|e| e.1).collect(),
        })
    }

    fn take(
        last: &mut Option<Self>,
        dir: &fs::File,
        root: &Path,
        prefix: &str,
    ) -> io::Result<Self> {
        let (_, stamp) = Identity::read(dir, true)?;
        match last.take() {
            Some(b) if b.dir == stamp && b.prefix == prefix => Ok(b),
            _ => Self::scan(root, prefix, stamp),
        }
    }

    fn reserve(&mut self, root: &Path, id: &str, bytes: u64) -> io::Result<()> {
        if let Some(i) = self.oldest.iter().position(|e| e.0 == id) {
            unlink(&root.join(id).with_extension("hnp"))?;
            self.total -= self.oldest.remove(i).unwrap().1;
        }
        while self.total + bytes > BYTES || self.oldest.len() >= FILES {
            let (old, size) = self.oldest.pop_front().ok_or(io::ErrorKind::InvalidData)?;
            unlink(&root.join(old).with_extension("hnp"))?;
            self.total -= size;
        }
        self.total += bytes;
        self.oldest.push_back((id.to_owned(), bytes));
        Ok(())
    }
}

// Called only under the library mutation mutex. Take the snapshot out so
// that *any* failed mutation forces recounting on the next publication.
pub(super) fn publish(
    item: &Item,
    dir: &fs::File,
    len: usize,
    cancelled: &impl Fn() -> bool,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    let root = item.folder.path.join(DIR);
    let prefix = &item.folder.prefix;
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let mut budget = Budget::take(&mut last, dir, &root, prefix)?;
    if cancelled() {
        *last = Some(budget);
        return Err(io::ErrorKind::Interrupted.into());
    }
    budget.reserve(&root, item.id(), charge(len as u64))?;
    let path = root.join(item.id()).with_extension("hnp");
    // Never truncate an existing file or hard link. No sharing until close,
    // so readers cannot observe partial data. A crash leaves at most a
    // bounded, checksummed miss at the exact path removed by deletion.
    let mut file = fs::File::options()
        .create_new(true)
        .write(true)
        .share_mode(0)
        .open(&path)?;
    let result = write(&mut file);
    drop(file);
    if result.is_err() || cancelled() || item.original().is_none() {
        let _ = unlink(&path);
        result?;
        return Err(io::ErrorKind::Interrupted.into());
    }
    budget.dir = Identity::read(dir, true)?.1;
    *last = Some(budget);
    Ok(())
}

// Explorer deletions while the app was closed can't use the synchronous
// removal path. Reuse the gallery index. Only probe a PNG if it was absent
// from that snapshot, and require a definite NotFound before unlinking.
pub(in crate::surface::gallery) fn prune(
    folder: &Folder,
    contains: impl Fn(&str) -> bool,
) -> io::Result<()> {
    let root = folder.path.join(DIR);
    fs::symlink_metadata(&root)?;
    let _guard = mutation(&folder.path, 0)?;
    let dir = pin(&root)?;
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let budget = Budget::take(&mut last, &dir, &root, &folder.prefix)?;
    let mut changed = false;
    for (id, _) in &budget.oldest {
        if !contains(id)
            && matches!(fs::symlink_metadata(folder.path.join(id).with_extension("png")),
                Err(e) if e.kind() == io::ErrorKind::NotFound)
        {
            unlink(&root.join(id).with_extension("hnp"))?;
            changed = true;
        }
    }
    if !changed {
        *last = Some(budget);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacement_and_both_limits_evict_oldest_first() {
        let f = crate::surface::gallery::thumbnail::PngFixture::new(1, 1, &[]);
        let root = &f.item.folder.path;
        let mut b = Budget {
            dir: Identity::default(),
            prefix: String::new(),
            total: 0,
            oldest: VecDeque::new(),
        };
        assert_eq!(charge(1), 4096);
        assert_eq!(charge(4097), 8192);
        for i in 0..FILES {
            b.reserve(root, &i.to_string(), charge(1)).unwrap();
        }
        fs::write(root.join("0.hnp"), b"old").unwrap();
        b.reserve(root, "added", charge(1)).unwrap();
        assert_eq!(b.oldest.len(), FILES);
        assert!(!root.join("0.hnp").exists());
        b.reserve(root, "added", BYTES - 4096).unwrap();
        assert_eq!(b.oldest.len(), 2);
        assert_eq!(b.oldest.front().unwrap().0, (FILES - 1).to_string());
        assert_eq!(b.total, BYTES);
        b.reserve(root, "added", charge(1)).unwrap();
        assert_eq!(b.total, 8192);
        assert_eq!(b.oldest.len(), 2);
    }
}
