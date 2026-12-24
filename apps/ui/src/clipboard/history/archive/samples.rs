//! Isolated archive inputs. No clipboard handle, live archive or application settings.
use super::*;

pub(in crate::clipboard) struct Samples {
    pub(in crate::clipboard) reference: History,
    pub(in crate::clipboard) saved: History,
    path: PathBuf,
}

impl Samples {
    pub(in crate::clipboard) fn new(values: impl IntoIterator<Item = Content>, disk: bool) -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("clip-reader-{}-{nonce}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let mut result = Self {
            path,
            reference: History::default(),
            saved: History::default(),
        };
        let notify = Notify {
            pending: Arc::default(),
            wake: bounded(1).0,
        };
        for (i, value) in values.into_iter().enumerate() {
            let mut item = Item::new(value).unwrap();
            item.id = i + 1;
            item.pinned = i < 6;
            item.source = Some("synthetic.exe".into());
            let mut raw = Item::new(item.content.clone()).unwrap();
            raw.id = item.id;
            raw.pinned = item.pinned;
            raw.source = item.source.clone();
            if matches!(item.content, Content::Text(_) | Content::Files(_)) {
                let backing = disk.then(|| {
                    let meta = Meta::of(&item);
                    meta.save(&result.path, &item.content).unwrap();
                    meta.path(&result.path)
                });
                Record::offload(&mut item, backing, &notify).unwrap();
            } else {
                raw.ocr = Some("合成标注".into());
                item.ocr = raw.ocr.clone();
            }
            *result.reference.used(raw.thumbnail.is_some()) += raw.cost;
            *result.saved.used(item.thumbnail.is_some()) += item.cost;
            result.reference.items.push(raw);
            result.saved.items.push(item);
        }
        result
    }

    pub(in crate::clipboard) fn corrupt(&self, id: usize) {
        fs::write(self.path.join(format!("{id:016x}.dat")), b"damaged").unwrap();
    }
}

impl Drop for Samples {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}
