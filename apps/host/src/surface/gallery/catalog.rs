//! Disposable, metadata-only index. Host and UI own independent snapshots.
//! Arm before enumeration, reconcile by document, and distrust a missing
//! notification, changed directory identity or incomplete enumeration.
use super::*;
use change::Watch;
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicU64, Ordering},
};

type Documents = BTreeMap<String, Item>;
static CURRENT: Mutex<Catalog> = Mutex::new(Catalog(None));

#[derive(Default)]
pub(super) struct Catalog(Option<View>);
struct View {
    dir: Arc<Folder>,
    root: Identity,
    details: bool,
    items: Documents,
    watch: Option<Watch>,
}

fn current() -> std::sync::MutexGuard<'static, Catalog> {
    CURRENT.lock().unwrap_or_else(|error| {
        let mut catalog = error.into_inner();
        catalog.0 = None;
        CURRENT.clear_poison();
        catalog
    })
}

pub(super) fn listing(dir: Folder, force: bool) -> io::Result<Listing> {
    current().listing(dir, force)
}

pub(super) fn published(dir: Folder, path: &Path, protect: Option<&str>) -> io::Result<()> {
    current().retain(dir, path, limit() as usize, protect)
}

impl Catalog {
    #[cfg(test)]
    pub(super) fn list(&mut self, dir: Folder, force: bool) -> io::Result<Vec<Item>> {
        self.listing(dir, force).map(|page| page.items)
    }

    pub(super) fn listing(&mut self, dir: Folder, force: bool) -> io::Result<Listing> {
        let view = self.refresh(dir, true, force, None)?;
        // Capture the identity under the same catalog lock as the items.
        let directory = Some(DirectoryId {
            volume: view.root.volume,
            index: view.root.index,
            namespace: view.dir.prefix.clone(),
        });
        let rows: Vec<_> = view.items.values().rev().cloned().collect();
        // An external restore may exceed the product's normal capacity.
        // Keep all documents visible, but don't retain an unbounded cache.
        if rows.len() > 1000 || rows.iter().map(Item::version_count).sum::<usize>() > 20_000 {
            self.0 = None;
        }
        Ok(Listing {
            directory,
            items: rows,
        })
    }

    pub(super) fn retain(
        &mut self,
        dir: Folder,
        path: &Path,
        limit: usize,
        protect: Option<&str>,
    ) -> io::Result<()> {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(io::ErrorKind::InvalidInput)?;
        let id = name
            .strip_suffix(".png")
            .ok_or(io::ErrorKind::InvalidInput)?;
        let mut view = self.refresh(dir.clone(), false, false, Some(name))?;
        if !view.items.contains_key(id) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        for _ in 0..view.items.len().saturating_sub(limit) {
            if view.items.len() <= limit {
                break;
            }
            // Always try the oldest eligible document. remove() claims the whole
            // revision chain. If busy, warn and retry later instead of silently
            // evicting a newer document just to satisfy the count limit.
            let Some((key, item)) = view
                .items
                .iter()
                .find(|(key, _)| key.as_str() != id && protect != Some(key.as_str()))
            else {
                break;
            };
            // Never continue deleting from a snapshot changed underneath us.
            if Identity::directory(&view.dir.path)? != view.root || !item.remove() {
                self.0 = None;
                return Err(io::ErrorKind::Interrupted.into());
            }
            let key = key.clone();
            view.items.remove(&key);
            if view.items.len() > limit {
                view = self.refresh(dir.clone(), false, false, None)?;
            }
        }
        Ok(())
    }

    fn refresh(
        &mut self,
        dir: Folder,
        details: bool,
        force: bool,
        hint: Option<&str>,
    ) -> io::Result<&mut View> {
        let mut prior = self.0.take().filter(|view| *view.dir == dir);
        if !force
            && let Some(view) = prior.as_mut()
            && (!details || view.details)
            && view.watch.is_some()
            && view.reconcile(hint).is_ok()
        {
            self.0 = prior;
        } else {
            let dir = Arc::new(dir);
            let root = Identity::directory(&dir.path)?;
            let watch = Watch::start(&dir.path, root).ok();
            let items = scan(&dir, details, prior.as_ref())?;
            let mut view = View {
                dir,
                root,
                details,
                items,
                watch,
            };
            view.reconcile(None)?;
            self.0 = Some(view);
        }
        Ok(self.0.as_mut().unwrap())
    }
}

impl View {
    fn reconcile(&mut self, mut hint: Option<&str>) -> io::Result<()> {
        for _ in 0..4 {
            let root = Identity::directory(&self.dir.path)?;
            if (self.root.volume, self.root.index) != (root.volume, root.index) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let names = match self.watch.as_mut() {
                Some(watch) => watch.drain()?,
                None => vec![],
            };
            if names.is_empty() && root != self.root {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let mut changed = BTreeMap::new();
            for name in names.iter().map(String::as_str).chain(hint.take()) {
                let Some((stem, ext)) = name.rsplit_once('.') else {
                    continue;
                };
                if ext != "png" && !(self.details && matches!(ext, "tags" | "ocr" | "thumb")) {
                    continue;
                }
                if !valid(&self.dir, stem) {
                    continue;
                }
                let doc = stem.split_once("-v").map_or(stem, |(id, _)| id);
                let thumb = changed.entry(doc.to_owned()).or_insert(false);
                *thumb |= ext == "thumb";
            }
            self.root = root;
            let mut removed = false;
            for (doc, thumb) in changed {
                if let Some(mut item) = document(&self.dir, &doc)? {
                    if self.details {
                        let old = self.items.get(&doc);
                        removed |= old.is_some_and(|prior| {
                            prior.version_count() > item.version_count()
                                || prior.version > item.version
                        });
                        item.load_details(old, thumb);
                    }
                    self.items.insert(doc, item);
                } else {
                    removed |= self.items.remove(&doc).is_some();
                }
            }
            if removed && self.details {
                prune_missing(&self.dir, &self.items);
            }
            if Identity::directory(&self.dir.path)? == self.root && directory(false)? == *self.dir {
                return Ok(());
            }
        }
        Err(io::ErrorKind::Interrupted.into())
    }
}

fn valid(dir: &Folder, stem: &str) -> bool {
    stem.strip_prefix(&dir.prefix).and_then(parse_id).is_some()
}

fn scan(dir: &Arc<Folder>, details: bool, prior: Option<&View>) -> io::Result<Documents> {
    #[cfg(test)]
    tests::SCANS.update(|n| n + 1);
    let mut files = Vec::new();
    for entry in fs::read_dir(&dir.path)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.strip_suffix(".png").is_some_and(|id| valid(dir, id)) {
            let identity = stamp(&entry.path())?;
            let item = Item::parse(dir, name, identity).ok_or(io::ErrorKind::InvalidData)?;
            files.push(item);
        }
    }
    let mut items = Documents::new();
    for mut item in revision::group(files) {
        if details {
            item.load_details(prior.and_then(|v| v.items.get(item.document_id())), true);
        }
        items.insert(item.document_id().to_owned(), item);
    }
    if details {
        prune_missing(dir, &items);
    }
    Ok(items)
}

fn prune_missing(dir: &Folder, items: &Documents) {
    let _ = cache::prune(dir, |id| {
        let doc = id.split_once("-v").map_or(id, |(stem, _)| stem);
        items
            .get(doc)
            .is_some_and(|head| head.id() == id || head.previous.iter().any(|old| old.id() == id))
    });
}

// A single document may have a missing original or a gap after revision
// trimming. Resolve only its own suffixes, never guess the previous version.
fn document(dir: &Arc<Folder>, doc: &str) -> io::Result<Option<Item>> {
    let name = format!("{doc}.png");
    let mut base =
        Item::parse(dir, &name, (0, Identity::default())).ok_or(io::ErrorKind::InvalidData)?;
    let versions = base.revisions().ok_or(io::ErrorKind::Interrupted)?;
    let mut files = Vec::new();
    match stamp(&dir.path.join(&name)) {
        Ok(identity) => {
            (base.bytes, base.file) = identity;
            files.push(base);
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    for version in versions {
        let name = format!("{doc}-v{version:08}.png");
        let identity = stamp(&dir.path.join(&name))?;
        files.push(Item::parse(dir, &name, identity).ok_or(io::ErrorKind::InvalidData)?);
    }
    Ok(revision::group(files).pop())
}

impl Item {
    fn load_details(&mut self, prior: Option<&Item>, thumb_changed: bool) {
        static TOKEN: AtomicU64 = AtomicU64::new(1);
        // A sidecar replacement can change the body without changing its
        // character count or the PNG. Only reuse untouched search results.
        self.ocr_token = TOKEN.fetch_add(1, Ordering::Relaxed);
        self.thumbnail_token = match prior {
            Some(old) if !thumb_changed && self.same_file(old) => old.thumbnail_token,
            _ => self.ocr_token,
        };
        // Legacy thumbnails have no identity field. Never reuse one after
        // observing a replacement PNG under the same filename.
        self.replaced =
            prior.is_some_and(|old| old.id == self.id && (old.replaced || !self.same_file(old)));
        let path = self.folder.path.join(self.id()).with_extension("png");
        self.damaged = !self.dimensions(&path);
        self.ocr = if self.damaged {
            // Keep a damaged head deletable; its predecessor may be sensitive.
            Ocr::Failed
        } else {
            self.index_status(&path)
        };
        if let Some(data) = bounded(
            &self
                .folder
                .path
                .join(self.document_id())
                .with_extension("tags"),
            1024,
        ) && let Ok(text) = String::from_utf8(data)
        {
            self.tags = text
                .lines()
                .filter(|s| !s.trim().is_empty() && s.encode_utf16().count() <= 24)
                .take(8)
                .map(str::to_owned)
                .collect();
        }
    }
}
