use super::*;
mod measure;
mod source_cleanup;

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
fn pending_rows_cannot_be_evicted_just_to_free_ram() {
    let sample = Sample::new("pending-insert");
    let Loaded(mut h, mut writer, _) = sample.open(500);
    for i in 0..32 {
        add(&mut h, Content::Text(format!("{i:02}{}", "p".repeat(32766))));
    }
    assert_eq!(h.payload_bytes(), 1024 * 1024);
    assert!(h.add("new".into()).is_err());
    assert_eq!(h.len(), 32);
    save(&mut writer, &h);
    assert!(h.add("new".into()).is_ok());
    assert_eq!(h.len(), 33);
    assert!(h.get(1).is_some());
}

#[test]
fn old_and_missing_pair_fields_upgrade_only_after_an_authenticated_original_read() {
    let sample = Sample::new("summary-legacy");
    let Loaded(mut h, mut writer, _) = sample.open(500);
    let id = add(
        &mut h,
        Content::Text(format!("{}标有目稀", "存档文本".repeat(36))),
    );
    save(&mut writer, &h);
    drop((h, writer));
    let file = sample.0.join(records::FILE);
    let index = fs::read(sample.0.join(INDEX)).unwrap();
    let (current, _) = read(&file, 8192, &index).unwrap();
    let bytes = current.data();
    assert_eq!(&bytes[..8], b"HLNSUM03");
    // Recreate V2's single encrypted entry. Its 71-byte header contains
    // the old letter filter and no optional fields before the preview.
    let mut old = b"HLNSUM02".to_vec();
    old.extend_from_slice(&bytes[9..9 + 71]);
    old[8 + 20] &= 0x7f;
    old.extend_from_slice(&bytes[9 + 71 + bytes[8] as usize..]);
    write(&file, &old, &index).unwrap();
    let query = SearchMask::query("稀有目标");
    for cycle in 0..3 {
        let Loaded(h, mut writer, _) = sample.open(500);
        let Content::Saved(record) = &h.get(id).unwrap().content else {
            panic!()
        };
        assert_eq!(record.possible(&query), cycle != 2);
        assert!(record.possible(&SearchMask::query("标有目稀")));
        if cycle == 1 {
            assert!(record.original().is_ok());
            assert!(!record.possible(&query));
        }
        save(&mut writer, &h);
    }
    // Incomplete or unsupported summaries rebuild from the original.
    let index = fs::read(sample.0.join(INDEX)).unwrap();
    let mut unsupported = bytes.to_vec();
    unsupported[8] = 255;
    for broken in [&bytes[..9 + 71 + 1], &unsupported] {
        write(&file, broken, &index).unwrap();
        let Loaded(h, _writer, _) = sample.open(500);
        let Content::Saved(record) = &h.get(id).unwrap().content else {
            panic!()
        };
        assert!(!record.possible(&query));
        assert!(record.original().is_ok());
        assert_eq!(fs::read(sample.0.join(INDEX)).unwrap(), index);
    }
}

#[test]
fn packed_summaries_bind_to_the_index_and_never_skip_cleanup_verification() {
    use crate::clipboard::filters::Scope;
    use std::sync::atomic::AtomicBool;
    let sample = Sample::new("summary-cleanup");
    let Loaded(mut h, mut writer, _) = sample.open(500);
    let pin = add(&mut h, text(0));
    h.pin(pin);
    for i in 1..=100 {
        add(
            &mut h,
            Content::Text(format!("{} {i} 标有目稀", "存档文本".repeat(36))),
        );
    }
    let hit = add(&mut h, Content::Text("稀有目标".into()));
    save(&mut writer, &h);
    drop((h, writer));
    let file = sample.0.join(records::FILE);
    let index = fs::read(sample.0.join(INDEX)).unwrap();
    let (packed, sealed) = read(&file, 100_000, &index).unwrap();
    assert!(packed.data().starts_with(b"HLNZSM01"));
    let Loaded(mut h, mut writer, _) = sample.open(500);
    let query = "稀有目标";
    let mask = SearchMask::query(query);
    let possible: Vec<_> = h
        .records(Category::All, false)
        .into_iter()
        .filter_map(|(id, record)| record.possible(&mask).then_some(id))
        .collect();
    assert_eq!(possible, [hit]);
    let scope = Scope::default();
    let matched = |id| id == hit;
    let plan = h.removal_plan(&scope, query, Category::Text, false, matched);
    assert_eq!(plan.counts(), (1, 1, 0));
    let watch = writer.verification().check(&sample.0).unwrap();
    Record::take_original_reads();
    assert!(plan.readable(&AtomicBool::new(false)));
    assert_eq!(Record::take_original_reads(), 1);
    assert!(watch.unchanged());
    assert!(h.remove_reviewed(&plan, &scope, query, Category::Text, false, matched));
    save(&mut writer, &h);
    drop((h, writer));
    assert!(!watch.unchanged());
    assert!(!sample.data(hit).exists());
    let current = fs::read(sample.0.join(INDEX)).unwrap();
    assert_ne!(current, index);
    // A stale compressed cache cannot resurrect deleted rows.
    fs::write(&file, sealed).unwrap();
    assert!(read(&file, 100_000, &current).is_err());
    let Loaded(h, _writer, _) = sample.open(500);
    assert_eq!((h.len(), h.anomalies()), (101, 0));
    assert!(h.get(pin).unwrap().pinned);
    assert!(h.get(hit).is_none());
    assert!(
        h.records(Category::All, false)
            .iter()
            .all(|(_, record)| !record.possible(&mask))
    );
}

#[test]
fn a_complete_preview_never_authorizes_cleanup_of_a_damaged_original() {
    use crate::clipboard::filters::Scope;
    use std::sync::atomic::AtomicBool;
    let sample = Sample::new("unreadable-match");
    let Loaded(mut h, mut writer, _) = sample.open(500);
    let id = add(&mut h, Content::Text("find me".into()));
    save(&mut writer, &h);
    drop((h, writer));
    // The optional summary still matches the committed index. Detect the
    // damaged backing during the mandatory check before any deletion.
    fs::write(sample.data(id), b"broken").unwrap();
    let Loaded(mut h, _writer, _) = sample.open(500);
    let scope = Scope::for_source("sample.exe");
    let rows = h.records_in(Category::Text, false, &scope);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].1.complete_preview());
    let plan = h.removal_plan(&scope, "find me", Category::Text, false, |i| i == id);
    assert_eq!(plan.counts(), (1, 1, 0));
    assert!(!plan.readable(&AtomicBool::new(false)));
    assert!(!h.remove_reviewed(&plan, &scope, "find me", Category::Text, false, |i| i == id));
    assert!(h.collect_failures());
    assert_eq!((h.len(), h.anomalies()), (0, 1));
    assert_eq!(fs::read(sample.data(id)).unwrap(), b"broken");
}

#[test]
fn cleanup_checks_backings_directory_and_the_committed_generation_before_mutation() {
    use crate::clipboard::filters::Scope;
    use std::sync::atomic::AtomicBool;
    let sample = Sample::new("review");
    let Loaded(mut h, mut writer, _) = sample.open(500);
    let pin = add(&mut h, text(0));
    h.pin(pin);
    let text = add(&mut h, text(1));
    let files = add(&mut h, Content::Files(vec!["Z:\\sample.txt".into()]));
    let photo = add(&mut h, image());
    let scope = Scope::default();
    let stop = AtomicBool::new(false);
    let review = h.removal_plan(&scope, "sample", Category::Text, false, |_| true);
    assert!(review.persistent());
    assert!(!review.readable(&stop));
    save(&mut writer, &h);
    assert!(review.readable(&stop));
    assert!(!review.readable(&AtomicBool::new(true)));
    assert_eq!(review.counts(), (2, 1, 1));
    assert!(
        writer
            .verification()
            .check(&sample.0.join("another"))
            .is_none()
    );
    let watch = writer.verification().check(&sample.0).unwrap();
    assert!(watch.quiet());
    assert!(h.remove_reviewed(&review, &scope, "sample", Category::Text, false, |_| true));
    save(&mut writer, &h);
    assert!(!watch.unchanged());
    assert!(!sample.data(text).exists());
    for id in [pin, files, photo] {
        assert!(sample.data(id).exists());
    }
    drop(writer);
    let Loaded(h, writer, _) = sample.open(500);
    let plan = h.removal_plan(&scope, "", Category::All, false, |_| false);
    assert_eq!(plan.counts(), (3, 2, 1));
    assert!(plan.readable(&stop));
    let watch = writer.verification().check(&sample.0).unwrap();
    fs::write(sample.data(photo), b"broken").unwrap();
    assert!(!watch.unchanged());
    assert!(!plan.readable(&stop));
    fs::write(sample.0.join(INDEX), b"replaced").unwrap();
    assert!(writer.verification().check(&sample.0).is_none());
}

#[test]
fn cleanup_holds_the_directory_through_child_writes_and_removal() {
    let sample = Sample::new("review-directory");
    let root = sample.0.join("History-v1");
    let moved = sample.0.join("moved");
    fs::create_dir(&root).unwrap();
    let guard = records::watch::hold_for_save(&root).unwrap();
    assert!(fs::rename(&root, &moved).is_err());
    fs::write(root.join("stage"), b"child").unwrap();
    fs::rename(root.join("stage"), root.join("published")).unwrap();
    fs::remove_file(root.join("published")).unwrap();
    drop(guard);
    fs::rename(&root, &moved).unwrap();
}

#[test]
fn cleanup_refuses_a_new_directory_even_if_its_index_bytes_match() {
    let first = Sample::new("review-first");
    let replacement = Sample::new("review-replacement");
    let original = records::watch::identity(&first.0).unwrap();
    let Loaded(mut h, mut writer, _) = first.open(500);
    add(&mut h, text(1));
    save(&mut writer, &h);
    let index = fs::read(first.0.join(INDEX)).unwrap();
    fs::write(replacement.0.join(INDEX), &index).unwrap();
    let swapped = Archive {
        root: replacement.0.clone(),
        root_id: Some(original),
        generation: Some(index),
        sources: sources::State::default(),
        held: HashSet::new(),
        files: HashMap::new(),
        cache: photos::Cache::default(),
    };
    assert!(swapped.check_generation().is_err());
}

#[test]
fn cleanup_write_receipt_reports_only_a_memory_change_if_the_index_was_replaced() {
    use crate::clipboard::filters::Scope;
    let sample = Sample::new("review-failed");
    let Loaded(mut h, mut writer, _) = sample.open(500);
    let id = add(&mut h, text(1));
    save(&mut writer, &h);
    let scope = Scope::default();
    let review = h.removal_plan(&scope, "sample", Category::Text, false, |_| true);
    assert!(writer.verification().check(&sample.0).is_some());
    assert!(h.remove_reviewed(&review, &scope, "sample", Category::Text, false, |_| true));
    assert_eq!(h.len(), 0);
    let index = sample.0.join(INDEX);
    fs::write(&index, b"replacement").unwrap();
    assert_eq!(writer.flush(&h).recv_blocking(), Ok(false));
    assert_eq!(h.disk.load(Ordering::Relaxed), usize::MAX);
    assert!(sample.data(id).exists());
    assert_eq!(fs::read(index).unwrap(), b"replacement");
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
