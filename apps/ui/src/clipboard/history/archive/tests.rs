use super::*;

struct Sample(PathBuf);
impl Sample {
    fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .unwrap()
            .join(format!(
                ".tmp-clipboard-{name}-{}-{}",
                std::process::id(),
                now()
            ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn open(&self, ordinary: usize) -> Loaded {
        open(
            self.0.clone(),
            ClipboardLimits { ordinary, days: 30 },
            ClipboardStorage::default(),
        )
        .unwrap()
    }
    fn data(&self, id: usize) -> PathBuf {
        self.0.join(format!("{id:016x}.dat"))
    }
}
impl Drop for Sample {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn save(writer: &mut Writer, h: &History) {
    assert_eq!(writer.flush(h).recv_blocking(), Ok(true));
}
fn add(h: &mut History, value: Content) -> usize {
    let id = h.insert(Item::new(value).unwrap()).unwrap();
    h.recorded(id, Some("sample.exe".into()), true);
    id
}
fn image() -> Content {
    Content::Image(Bitmap::from_session_pixels(1, 1, vec![3, 5, 7, 0]).unwrap())
}
fn text(n: usize) -> Content {
    Content::Text(format!("sample {n}"))
}

#[test]
fn thousand_lazy_originals_isolate_persist_and_repair_once() {
    let sample = Sample::new("thousand");
    let Loaded(mut h, mut writer, _) = sample.open(1100);
    for i in 1..=998 {
        let id = add(&mut h, text(i));
        if i <= 2 {
            h.pin(id);
        }
    }
    let files = add(
        &mut h,
        Content::Files(vec!["Z:\\synthetic\\sample.txt".into()]),
    );
    let photo = add(&mut h, image());
    save(&mut writer, &h);
    drop(writer);
    let ids = [1, files, photo];
    let originals = ids.map(|id| fs::read(sample.data(id)).unwrap());
    fs::remove_file(sample.data(1)).unwrap();
    fs::write(sample.data(files), &originals[1][..5]).unwrap();
    let mut invalid = photo.to_le_bytes().to_vec();
    invalid.extend([3, 0, 0, 0]);
    write(&sample.data(photo), &invalid, &[]).unwrap();
    let Loaded(mut h, mut writer, changes) = sample.open(1100);
    assert_eq!((h.len(), h.anomalies()), (1000, 0));
    let previous = h.get(1).unwrap().recorded;
    for id in [1, files] {
        let Content::Saved(record) = &h.get(id).unwrap().content else {
            panic!()
        };
        assert!(record.original().is_err());
    }
    let Content::Archived(picture) = h.get(photo).unwrap().content.clone() else {
        panic!()
    };
    assert!(picture.tile(48).is_some());
    assert!(picture.original().is_err());
    assert!(changes.try_recv().is_ok());
    assert!(h.collect_failures());
    assert_eq!((h.len(), h.anomalies()), (997, 3));
    assert_eq!(add(&mut h, text(1001)), 1001);
    save(&mut writer, &h);
    drop(writer);
    assert_eq!(fs::read(sample.data(files)).unwrap(), originals[1][..5]);
    assert_eq!(
        read(&sample.data(photo), 100, &[]).unwrap().0.data(),
        invalid
    );
    let Loaded(mut h, mut writer, _) = sample.open(1100);
    assert_eq!((h.len(), h.anomalies()), (998, 3));
    assert!(h.get(2).unwrap().pinned);
    for item in &h.items {
        let Content::Saved(record) = &item.content else {
            panic!()
        };
        assert_eq!(record.original().unwrap(), text(item.id));
    }
    assert_eq!(h.restore(writer.repair(&h)()), 0);
    for (id, bytes) in ids.into_iter().zip(originals) {
        fs::write(sample.data(id), bytes).unwrap();
    }
    let stale = writer.repair(&h)();
    assert_eq!(h.restore(writer.repair(&h)()), 3);
    assert_eq!(h.restore(stale), 0);
    assert_eq!((h.len(), h.anomalies()), (1001, 0));
    assert_eq!(h.get(1).unwrap().recorded, previous);
    assert!(h.get(1).unwrap().pinned);
    assert_eq!(h.get(1).unwrap().source.as_deref(), Some("sample.exe"));
    save(&mut writer, &h);
    drop(writer);
    let Loaded(h, _, _) = sample.open(1100);
    assert_eq!((h.len(), h.anomalies()), (1001, 0));
    assert!(h.get(1).unwrap().pinned);
    assert!(h.get(photo).unwrap().content.original().is_ok());
}

#[test]
fn eager_failure_does_not_consume_capacity_or_delete_held_original() {
    let sample = Sample::new("evict");
    let Loaded(mut h, mut writer, _) = sample.open(10);
    for i in 1..=4 {
        add(&mut h, text(i));
    }
    h.pin(1);
    save(&mut writer, &h);
    drop(writer);
    fs::write(sample.0.join(records::FILE), b"broken summary").unwrap();
    fs::write(sample.0.join("sources.bin"), b"broken source").unwrap();
    fs::write(sample.data(4), b"truncated").unwrap();
    let Loaded(mut h, mut writer, _) = sample.open(2);
    assert_eq!((h.len(), h.anomalies()), (3, 1));
    assert!(h.get(1).unwrap().pinned);
    assert_eq!(add(&mut h, text(5)), 5);
    save(&mut writer, &h);
    drop(writer);
    assert!(!sample.data(2).exists());
    assert!(sample.data(1).exists() && sample.data(3).exists());
    assert_eq!(fs::read(sample.data(4)).unwrap(), b"truncated");
    let Loaded(mut h, mut writer, _) = sample.open(2);
    h.clear_unpinned();
    save(&mut writer, &h);
    assert!(sample.data(1).exists() && sample.data(4).exists());
    assert_eq!((h.len(), h.anomalies()), (1, 1));
}

#[test]
fn interrupted_isolation_and_untrusted_index_preserve_previous_library() {
    let sample = Sample::new("commit");
    let Loaded(mut h, mut writer, _) = sample.open(10);
    add(&mut h, text(1));
    add(&mut h, text(2));
    save(&mut writer, &h);
    let index = sample.0.join(INDEX);
    let previous = fs::read(&index).unwrap();
    let stage = index.with_extension(format!("{}.pending", std::process::id()));
    fs::write(&stage, b"occupied").unwrap();
    fs::write(sample.data(1), b"broken").unwrap();
    let Content::Saved(record) = &h.get(1).unwrap().content else {
        panic!()
    };
    assert!(record.original().is_err());
    h.clear_unpinned();
    assert_eq!(writer.flush(&h).recv_blocking(), Ok(false));
    assert_eq!(fs::read(&index).unwrap(), previous);
    assert!(sample.data(1).exists() && sample.data(2).exists());
    fs::remove_file(stage).unwrap();
    save(&mut writer, &h);
    assert!(sample.data(1).exists() && !sample.data(2).exists());
    fs::write(&index, b"bad").unwrap();
    assert_eq!(writer.flush(&h).recv_blocking(), Ok(false));
    drop(writer);
    let blocked = || {
        open(
            sample.0.clone(),
            ClipboardLimits::default(),
            ClipboardStorage::default(),
        )
        .is_err()
    };
    assert!(blocked());
    assert_eq!(fs::read(&index).unwrap(), b"bad");
    let mut duplicate = Blob::transform(&previous, false, &[])
        .unwrap()
        .data()
        .to_vec();
    duplicate.extend_from_within(16..33);
    write(&index, &duplicate, &[]).unwrap();
    assert!(blocked());
    fs::remove_file(&index).unwrap();
    assert!(blocked());
    assert_eq!(fs::read(sample.data(1)).unwrap(), b"broken");
}

#[test]
fn temporary_lock_can_be_retried_without_reusing_ids_or_losing_session_rows() {
    use std::os::windows::fs::OpenOptionsExt;
    let sample = Sample::new("locked");
    let Loaded(mut h, mut writer, _) = sample.open(10);
    let id = add(&mut h, text(1));
    save(&mut writer, &h);
    drop(writer);
    // Simulate an interruption after an original was sealed but before
    // the new index had been committed.
    fs::write(sample.data(2), b"orphan").unwrap();
    let Loaded(mut h, mut writer, _) = sample.open(10);
    let mut memory = History::default();
    let local = memory.add("session".to_owned()).unwrap();
    assert_eq!(local, id);
    assert!(h.adopt_session(&mut memory));
    assert_eq!(h.get(3).unwrap().recorded, 0);
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(sample.data(id))
        .unwrap();
    let Content::Saved(record) = &h.get(id).unwrap().content else {
        panic!()
    };
    assert!(record.original().is_err());
    assert!(h.collect_failures());
    assert_eq!(h.restore(writer.repair(&h)()), 0);
    assert_eq!(add(&mut h, text(4)), 4);
    save(&mut writer, &h);
    drop(lock);
    assert_eq!(h.restore(writer.repair(&h)()), 1);
    save(&mut writer, &h);
    drop(writer);
    let Loaded(h, _, _) = sample.open(10);
    assert_eq!((h.len(), h.anomalies()), (2, 0));
    assert!(h.get(id).is_some() && h.get(4).is_some());
    assert_eq!(fs::read(sample.data(2)).unwrap(), b"orphan");
}

#[test]
fn damaged_image_caches_fall_back_to_valid_original() {
    let sample = Sample::new("thumb");
    let Loaded(mut h, mut writer, _) = sample.open(10);
    let id = add(&mut h, image());
    save(&mut writer, &h);
    drop(writer);
    let original = fs::read(sample.data(id)).unwrap();
    for path in [
        sample.data(id).with_extension("thumb"),
        sample.0.join("pictures.bin"),
    ] {
        fs::write(&path, b"broken").unwrap();
        let Loaded(mut h, _writer, _) = sample.open(10);
        let Content::Archived(photo) = &h.get(id).unwrap().content else {
            panic!()
        };
        assert!(photo.tile(48).is_some());
        assert!(!h.collect_failures());
        assert_eq!(fs::read(sample.data(id)).unwrap(), original);
    }
}

#[test]
fn borrowed_archive_comparison_checks_every_field_length_and_order() {
    let mut items: Vec<_> = (0..5)
        .map(|i| {
            let mut item = Item::new(text(i)).unwrap();
            item.id = i;
            item.recorded = 20 + i as u64;
            item.pinned = i < 2;
            item.source = Some("sample.exe".into());
            item
        })
        .collect();
    let last: Vec<_> = items.iter().map(Meta::of).collect();
    assert!(Meta::unchanged(items.iter(), &last));
    assert!(!Meta::unchanged(items.iter().skip(1), &last));
    assert!(!Meta::unchanged(items.iter().take(4), &last));
    assert!(!Meta::unchanged(items.iter(), &last[..4]));
    assert!(!Meta::unchanged(items.iter().rev(), &last));
    for i in 0..items.len() {
        let old = &last[i];
        items[i].source = Some("different.exe".into());
        assert!(!Meta::unchanged(items.iter(), &last));
        items[i].source = None;
        assert!(!Meta::unchanged(items.iter(), &last));
        items[i].source.clone_from(&old.source);
        items[i].pinned = !old.pinned;
        assert!(!Meta::unchanged(items.iter(), &last));
        items[i].pinned = old.pinned;
        items[i].recorded += 1;
        assert!(!Meta::unchanged(items.iter(), &last));
        items[i].recorded = old.stamp;
        items[i].id += 100;
        assert!(!Meta::unchanged(items.iter(), &last));
        items[i].id = old.id;
    }
    assert!(Meta::unchanged(items.iter(), &last));
}
