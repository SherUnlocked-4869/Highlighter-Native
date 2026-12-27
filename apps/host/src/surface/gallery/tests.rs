use super::*;
use std::cell::{Cell, RefCell};
use std::time::Instant;
mod export_target;
mod ocr_search;
mod quick_png;

thread_local! {
    pub(super) static ROOT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    pub(super) static SCANS: Cell<usize> = const { Cell::new(0) };
    pub(super) static PROBES: Cell<usize> = const { Cell::new(0) };
}

pub(super) struct Sample(PathBuf, Vec<u8>);
impl Sample {
    pub(super) fn new() -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        let path = root.join(format!(
            ".tmp-gallery-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        ROOT.set(Some(path.clone()));
        let mut png = vec![];
        save::encode_frame((1, 1, &[1, 2, 3, 255]), false, true, &mut png).unwrap();
        Self(path, png)
    }
    pub(super) fn add(&self, n: usize) -> PathBuf {
        let path = self
            .0
            .join(format!("HN1-{n:020}-20261219000000-region-1-1.png"));
        fs::write(
            path.with_extension("thumb"),
            thumbnail(1, 1, &[1, 2, 3, 255], false, true),
        )
        .unwrap();
        fs::write(&path, &self.1).unwrap();
        path
    }
}
impl Drop for Sample {
    fn drop(&mut self) {
        ROOT.set(None);
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn incremental_gallery_cost() {
    for n in [10, 500, 1000] {
        let sample = Sample::new();
        for i in 0..n {
            sample.add(i);
        }
        let mut times = vec![];
        let mut totals = [0; 6];
        let mut host = catalog::Catalog::default();
        let mut home = catalog::Catalog::default();
        for i in 0..33 {
            let path = sample.add(n + i);
            SCANS.set(0);
            PROBES.set(0);
            let now = Instant::now();
            host.retain(directory(false).unwrap(), &path, n, None)
                .unwrap();
            let a = (SCANS.replace(0), PROBES.replace(0));
            let items = home.list(directory(false).unwrap(), false).unwrap();
            let b = (SCANS.replace(0), PROBES.replace(0));
            assert_eq!(items.len(), n);
            assert_eq!(items[0].id(), path.file_stem().unwrap().to_str().unwrap());
            let items = home.list(directory(false).unwrap(), false).unwrap();
            let c = (SCANS.replace(0), PROBES.replace(0));
            let us = now.elapsed().as_micros();
            assert_eq!(items.len(), n);
            if i >= 3 {
                times.push(us);
                for (slot, val) in totals.iter_mut().zip([a.0, a.1, b.0, b.1, c.0, c.1]) {
                    *slot += val;
                }
            }
        }
        times.sort_unstable();
        eprintln!(
            "n={n} scans/probes x30={totals:?} p50/p95/max(us)={}/{}/{}",
            times[14], times[28], times[29]
        );
        assert_eq!(totals[0] + totals[2] + totals[4], 0);
        assert!(totals[1] <= 30 * 10 && totals[3] <= 30 * 10 && totals[5] == 0);
    }
}

#[test]
fn notifications_survive_the_short_lived_writer() {
    let sample = Sample::new();
    let mut host = catalog::Catalog::default();
    for i in 0..6 {
        let root = sample.0.clone();
        let path = sample.add(i);
        host = thread::spawn(move || {
            ROOT.set(Some(root));
            host.retain(directory(false).unwrap(), &path, 3, None)
                .unwrap();
            assert_eq!(SCANS.get(), usize::from(i == 0));
            host
        })
        .join()
        .unwrap();
    }
}

fn live(catalog: &mut catalog::Catalog) -> Vec<Item> {
    catalog.list(directory(false).unwrap(), false).unwrap()
}

fn compare(catalog: &mut catalog::Catalog) -> Vec<Item> {
    let rows = live(catalog);
    let fresh = live(&mut catalog::Catalog::default());
    assert_eq!(rows.len(), fresh.len());
    for (a, b) in rows.iter().zip(&fresh) {
        assert!(a.same_file(b));
        assert_eq!(a.version_count(), b.version_count());
        assert_eq!(a.document_bytes(), b.document_bytes());
        assert!(
            a.previous
                .iter()
                .zip(&b.previous[..])
                .all(|(x, y)| x.same_file(y))
        );
        assert_eq!(
            (a.width, a.height, a.ocr, &a.tags),
            (b.width, b.height, b.ocr, &b.tags)
        );
    }
    rows
}

fn version(path: &Path, n: usize) -> PathBuf {
    path.with_file_name(format!(
        "{}-v{n:08}.png",
        path.file_stem().unwrap().to_str().unwrap()
    ))
}

#[test]
fn todo_reference_tracks_the_chosen_version_and_rejects_a_replaced_file() {
    use crate::todo::{Board, ImportMode, Task, ingress};
    let sample = Sample::new();
    let original = sample.add(1);
    let mut catalog = catalog::Catalog::default();
    let row = catalog.list(directory(false).unwrap(), true).unwrap().remove(0);
    let draft = ingress::capture(&row).unwrap();
    assert!(draft.original.is_empty());
    assert!(!draft.text.contains("HN1-"));
    let reference = draft.reference.unwrap();
    assert_eq!(reference.kind, "截图历史");
    assert!(!reference.target.contains(['\\', '/', ':']));
    let mut board = Board::default();
    let ids = board.import("自定义标题", ImportMode::One, Task {
        source: draft.source, reference: Some(reference.clone()), ..Default::default()
    }).unwrap();
    fs::write(version(&original, 2), &sample.1).unwrap();
    let newer = catalog.list(directory(false).unwrap(), true).unwrap().remove(0);
    assert_eq!(newer.version, 2);
    let linked = newer.reference_preview(&reference.target).unwrap();
    assert_eq!(linked.version, 1);
    assert!(linked.same_file(&row));
    assert_eq!(linked.preview_overview(64, || false).unwrap().2, [1,2,3,255]);
    // Same filename, dimensions and bytes, but a distinct file identity.
    fs::rename(&original, sample.0.join("detached.png")).unwrap();
    fs::write(&original, &sample.1).unwrap();
    let changed = catalog
        .list(directory(false).unwrap(), true)
        .unwrap()
        .remove(0);
    assert!(changed.reference_preview(&reference.target).is_none());
    assert!(
        ingress::capture_links_in(&[changed], true, &board)
            .unwrap()
            .is_empty()
    );
    assert!(ingress::capture(&row).is_err());
    let task = board.get(ids[0]).unwrap();
    assert_eq!(task.title, "自定义标题");
    assert_eq!(task.reference.as_ref(), Some(&reference));
}

#[test]
fn capture_links_match_every_saved_version_without_inspecting_image_data() {
    use crate::todo::{Board, Task, ingress};
    let sample = Sample::new();
    let path = sample.add(1);
    let mut catalog = catalog::Catalog::default();
    let mut list = || catalog.list(directory(false).unwrap(), true).unwrap();
    let first = ingress::capture(&list()[0]).unwrap().reference.unwrap();
    fs::write(version(&path, 2), &sample.1).unwrap();
    sample.add(2);
    let mut items = list();
    let other = ingress::capture(&items[0]).unwrap().reference.unwrap();
    let newer = ingress::capture(&items[1]).unwrap().reference.unwrap();
    let mut wrong = first.clone();
    wrong.kind = "文件".into();
    let mut marker = first.clone();
    marker.offset_ms = Some(0);
    let mut board = Board::default();
    for (id, reference) in [
        (7, first.clone()),
        (5, other),
        (4, newer),
        (3, first),
        (1, wrong),
        (2, marker),
    ] {
        board.tasks.push(Task {
            id,
            reference: Some(reference),
            title: format!("标题{id}"),
            done: (id == 7).then_some(1),
            trash: (id == 3).then_some(2),
            ..Default::default()
        });
    }
    PROBES.set(0);
    let found = ingress::capture_links_in(&items, false, &board).unwrap();
    assert_eq!(PROBES.get(), 0);
    assert_eq!(
        found
            .iter()
            .map(|x| (x.version, x.task, x.done, x.trash))
            .collect::<Vec<_>>(),
        [
            (1, 3, false, true),
            (1, 7, true, false),
            (2, 4, false, false),
            (1, 5, false, false),
        ]
    );
    assert_eq!(found[0].document, items[1].document_id());
    assert_eq!(found[3].document, items[0].document_id());
    assert!(found.iter().all(|x| x.title.is_none()));
    items.reverse();
    let visible = ingress::capture_links_in(&items, true, &board).unwrap();
    assert_eq!(visible[1].title.as_deref(), Some("标题7"));
    board.hide_title = true;
    items.push(items[0].clone());
    assert_eq!(
        ingress::capture_links_in(&items, true, &board).unwrap(),
        found
    );
}

#[test]
fn gallery_matches_full_scan_after_changes_and_pruning() {
    for n in [10, 500, 1000] {
        let sample = Sample::new();
        let oldest = sample.add(0);
        for i in 1..n - 1 {
            sample.add(i);
        }
        let target = sample.add(n - 1);
        let mut host = catalog::Catalog::default();
        let mut home = catalog::Catalog::default();
        let initial = compare(&mut home);
        assert_eq!(initial.len(), n);
        let original = &initial[0];
        original.set_tags(&["标签".into(), "测试".into()]).unwrap();
        let mut ocr = b"HTX1".to_vec();
        ocr.extend(original.bytes.to_le_bytes());
        ocr.extend(original.file.modified.to_le_bytes());
        ocr.extend(3u32.to_le_bytes());
        ocr.extend(b"abc");
        fs::write(target.with_extension("ocr"), &ocr).unwrap();
        let tagged = compare(&mut home);
        assert_eq!(tagged[0].tags, ["标签", "测试"]);
        assert_eq!(tagged[0].ocr, Ocr::Done(3));
        assert!(tagged[0].matches_ocr("abc"));
        assert_eq!(tagged[0].thumbnail_token(), original.thumbnail_token());
        ocr[24..].copy_from_slice(b"xyz");
        fs::write(target.with_extension("ocr"), ocr).unwrap();
        let updated = live(&mut home);
        assert_ne!(updated[0].ocr_token(), tagged[0].ocr_token());
        assert!(updated[0].matches_ocr("xyz"));
        assert_eq!(updated[1].ocr_token(), tagged[1].ocr_token());
        assert_eq!(updated[0].thumbnail_token(), tagged[0].thumbnail_token());
        fs::write(version(&target, 2), &sample.1).unwrap();
        fs::write(version(&target, 4), b"damaged").unwrap();
        fs::copy(
            target.with_extension("thumb"),
            version(&target, 4).with_extension("thumb"),
        )
        .unwrap();
        let damaged = compare(&mut home);
        assert_eq!(damaged[0].version, 4);
        assert_eq!(damaged[0].version_count(), 3);
        assert_eq!(damaged[0].ocr, Ocr::Failed);
        assert!(damaged[0].preview_at(2).is_none());
        assert!(damaged[0].thumbnail().is_none());
        assert!(!original.remove());
        fs::remove_file(version(&target, 4)).unwrap();
        let rollback = compare(&mut home);
        assert_eq!(rollback[0].version, 2);
        assert!(rollback[0].same_document(original));
        assert_eq!(rollback[0].tags, ["标签", "测试"]);
        assert!(rollback[0].preview_at(0).unwrap().same_file(original));
        assert_eq!(rollback[1].thumbnail_token(), initial[1].thumbnail_token());
        let extra = sample.add(n);
        host.retain(directory(false).unwrap(), &extra, n, None)
            .unwrap();
        assert!(!oldest.exists());
        let rows = compare(&mut home);
        assert_eq!(rows.len(), n);
        assert!(rows[1].same_document(original));
        assert!(rows[1].remove());
        let remaining = compare(&mut home);
        assert_eq!(remaining.len(), n - 1);
        assert!(!target.exists() && !version(&target, 2).exists());
        assert!(!target.with_extension("ocr").exists());
        assert!(!target.with_extension("tags").exists());
    }
}

#[test]
fn same_length_and_mtime_replacement_is_not_the_selected_image() {
    let sample = Sample::new();
    let path = sample.add(0);
    let mut home = catalog::Catalog::default();
    let original = live(&mut home).pop().unwrap();
    assert!(original.thumbnail().is_some());
    let input = EditInput::prepare(&original, |_| Ok(vec![1, 2, 3, 255])).unwrap();
    let editor = || Edit::open(&input.identity, &[], 1, 1, std::ptr::null_mut(), 0);
    assert!(editor().is_some());
    let mut ocr = b"HTX1".to_vec();
    ocr.extend(original.bytes.to_le_bytes());
    ocr.extend(original.file.modified.to_le_bytes());
    ocr.extend(3u32.to_le_bytes());
    ocr.extend(b"abc");
    fs::write(path.with_extension("ocr"), &ocr).unwrap();
    let indexed = live(&mut home).pop().unwrap();
    assert!(indexed.matches_ocr("abc"));
    let time = fs::metadata(&path).unwrap().modified().unwrap();
    let new = path.with_extension("new");
    fs::write(&new, &sample.1).unwrap();
    fs::File::options()
        .write(true)
        .open(&new)
        .unwrap()
        .set_modified(time)
        .unwrap();
    fs::rename(&new, &path).unwrap();
    let replacement = live(&mut home).pop().unwrap();
    assert_eq!(original.file.modified, replacement.file.modified);
    assert!(editor().is_none());
    assert!(!indexed.matches_ocr("abc"));
    assert_eq!(replacement.ocr, Ocr::Missing);
    assert!(!original.same_document(&replacement));
    assert!(!replacement.matches_key(&original.document_key()));
    assert!(original.original().is_none());
    assert!(!original.remove());
    assert_ne!(original.thumbnail_token(), replacement.thumbnail_token());
    assert!(replacement.thumbnail().is_none());
    fs::write(version(&path, 2), &sample.1).unwrap();
    let latest = live(&mut home).pop().unwrap();
    fs::write(&path, b"replaced").unwrap();
    assert!(!latest.remove());
    assert!(path.exists() && version(&path, 2).exists());
}

#[test]
fn switched_directory_manual_rebuild_and_protected_fork() {
    let sample = Sample::new();
    let mut home = catalog::Catalog::default();
    let a = sample.add(0);
    let b = sample.add(1);
    let old = live(&mut home);
    let other = Sample::new();
    other.add(1);
    let current = live(&mut home);
    assert_eq!(current.len(), 1);
    assert!(!current[0].same_document(&old[0]));
    assert!(!old[0].remove());
    ROOT.set(Some(sample.0.clone()));
    let mut host = catalog::Catalog::default();
    let copy = sample.add(2);
    host.retain(
        directory(false).unwrap(),
        &copy,
        2,
        Some(old[1].document_id()),
    )
    .unwrap();
    assert!(a.exists() && !b.exists() && copy.exists());
    let items = compare(&mut home);
    SCANS.set(0);
    let rebuilt = home.list(directory(false).unwrap(), true).unwrap();
    assert_eq!(SCANS.get(), 1);
    assert!(rebuilt[0].same_file(&items[0]));
    assert_ne!(rebuilt[0].thumbnail_token(), items[0].thumbnail_token());
}

#[test]
fn notification_overflow_rebuilds_before_retention() {
    let sample = Sample::new();
    let mut host = catalog::Catalog::default();
    let first = sample.add(0);
    let second = sample.add(1);
    host.retain(directory(false).unwrap(), &second, 2, None)
        .unwrap();
    fs::remove_file(first).unwrap();
    for i in 2..402 {
        sample.add(i);
    }
    let last = sample.add(402);
    SCANS.set(0);
    host.retain(directory(false).unwrap(), &last, 402, None)
        .unwrap();
    assert_eq!(SCANS.get(), 1);
    assert!(second.exists());
    assert_eq!(live(&mut catalog::Catalog::default()).len(), 402);
}

#[test]
fn rotation_preserves_the_original_and_flattened_anchor() {
    let sample = Sample::new();
    let path = sample.add(0);
    let mut home = catalog::Catalog::default();
    let original = live(&mut home).pop().unwrap();
    for n in 2..=24 {
        fs::write(version(&path, n), &sample.1).unwrap();
    }
    let head = live(&mut home).pop().unwrap();
    assert_eq!(head.version_count(), 24);
    // Same inputs as a successful V24 save anchored on an older flat V2.
    head.trim(&(2..24).collect::<Vec<_>>(), 2);
    let trimmed = compare(&mut home).pop().unwrap();
    assert!(trimmed.same_document(&original));
    assert_eq!(trimmed.version_count(), 20);
    assert_eq!(trimmed.version_at(0), Some(1));
    assert_eq!(trimmed.version_at(1), Some(2));
    assert_eq!(trimmed.version_at(2), Some(7));
    assert_eq!(trimmed.version, 24);
    assert!(!head.remove());
    assert!(trimmed.remove());
    assert!(compare(&mut home).is_empty());
}

#[test]
fn busy_head_preserves_dependencies_and_retries_eviction() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
    let sample = Sample::new();
    let base = sample.add(0);
    let head = version(&base, 2);
    fs::write(&head, &sample.1).unwrap();
    let next = sample.add(1);
    let mut host = catalog::Catalog::default();
    let busy = fs::File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&head)
        .unwrap();
    assert!(
        host.retain(directory(false).unwrap(), &next, 1, None)
            .is_err()
    );
    assert!(base.exists() && head.exists() && next.exists());
    let later = sample.add(2);
    assert!(
        host.retain(directory(false).unwrap(), &later, 2, None)
            .is_err()
    );
    assert!(base.exists() && head.exists() && next.exists() && later.exists());
    drop(busy);
    let newest = sample.add(3);
    host.retain(directory(false).unwrap(), &newest, 1, None)
        .unwrap();
    assert!(newest.exists() && !later.exists() && !next.exists());
    assert!(!base.exists() && !head.exists());
}

#[test]
fn writer_notifies_only_the_registered_process() {
    use crate::image_pin::HISTORY_CHANGED;
    use std::ptr::null_mut;
    use windows_sys::{Win32::UI::WindowsAndMessaging::*, core::w};
    // Only this isolated message-only window. Never look for a live home.
    unsafe {
        let hwnd = CreateWindowExW(
            0,
            w!("STATIC"),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            null_mut(),
            null_mut(),
            std::ptr::null(),
        );
        assert!(!hwnd.is_null());
        let mut msg = MSG::default();
        register_home(hwnd, std::process::id() + 1);
        thread::spawn(notify_home).join().unwrap();
        assert_eq!(
            PeekMessageW(&mut msg, hwnd, HISTORY_CHANGED, HISTORY_CHANGED, PM_REMOVE),
            0
        );
        register_home(hwnd, std::process::id());
        thread::spawn(notify_home).join().unwrap();
        assert_ne!(
            PeekMessageW(&mut msg, hwnd, HISTORY_CHANGED, HISTORY_CHANGED, PM_REMOVE),
            0
        );
        register_home(null_mut(), 0);
        DestroyWindow(hwnd);
    }
}

#[test]
fn session_bookmark_tracks_versions_and_rejects_replacement_roots() {
    let first = Sample::new();
    let orig = first.add(1);
    let mut catalog = catalog::Catalog::default();
    let page = catalog.listing(directory(false).unwrap(), false).unwrap();
    let key = page.items[0].document_key();
    first.add(2);
    fs::write(version(&orig, 2), &first.1).unwrap();
    let next = catalog.listing(directory(false).unwrap(), false).unwrap();
    assert_eq!(page.directory, next.directory);
    assert_eq!(next.items.len(), 2);
    assert!(!next.items[0].matches_key(&key));
    assert!(next.items[1].matches_key(&key));
    let restored = catalog.listing(directory(false).unwrap(), true).unwrap();
    assert_eq!(restored.directory, next.directory);
    assert!(restored.items[1].matches_key(&key));
    let second = Sample::new();
    second.add(1);
    let other = catalog.listing(directory(false).unwrap(), false).unwrap();
    assert_ne!(other.directory, next.directory);
    assert!(!other.items[0].matches_key(&key));
}

#[test]
fn pdf_review_preserves_all_51_pages_and_protects_existing_volumes() {
    let sample = Sample::new();
    for n in 0..51 { sample.add(n); }
    let items = live(&mut catalog::Catalog::default());
    let path = sample.0.join("核对.pdf");
    assert_eq!(pdf_batch::write(&path, &items).unwrap(), 51);
    assert!(!path.exists());
    for (i, count) in [(1,50), (2,1)] {
        let data = fs::read(sample.0.join(format!("核对-{i:02}.pdf"))).unwrap();
        assert!(String::from_utf8_lossy(&data).contains(&format!("/Count {count} /Kids")));
        assert!(data.ends_with(b"%%EOF\n"));
    }
    let first = sample.0.join("核对-01.pdf");
    fs::remove_file(&first).unwrap();
    assert_eq!(pdf_batch::write(&path, &items).unwrap_err().written, 0);
    assert!(!first.exists());
    fs::remove_file(items[50].original().unwrap()).unwrap();
    let stale = pdf_batch::write(&sample.0.join("stale.pdf"), &items).unwrap_err();
    assert_eq!((stale.written, stale.invalid), (0, Some(50)));
    assert!(!sample.0.join("stale-01.pdf").exists());
}

#[test]
fn pdf_review_rejects_corrupt_and_replaced_sources_without_destroying_output() {
    let sample = Sample::new();
    let src = sample.add(1);
    let items = live(&mut catalog::Catalog::default());
    let path = sample.0.join("previous.pdf");
    fs::write(&path, b"previous").unwrap();
    fs::remove_file(&src).unwrap();
    sample.add(1);
    assert_eq!(pdf_batch::write(&path, &items).unwrap_err().invalid, Some(0));
    fs::write(&src, vec![7; sample.1.len()]).unwrap();
    let corrupt = live(&mut catalog::Catalog::default());
    assert!(pdf_batch::write(&path, &corrupt).is_err());
    assert_eq!(fs::read(path).unwrap(), b"previous");
}

#[test]
fn pdf_review_reports_completed_volume_when_next_page_is_corrupt() {
    let sample = Sample::new();
    for i in 0..51 { sample.add(i); }
    let broken = sample.add(0);
    fs::write(broken, vec![0; sample.1.len()]).unwrap();
    let items = live(&mut catalog::Catalog::default());
    let error = pdf_batch::write(&sample.0.join("split.pdf"), &items).unwrap_err();
    assert_eq!((error.written, error.invalid), (50, Some(50)));
    assert!(sample.0.join("split-01.pdf").exists());
    assert!(!sample.0.join("split-02.pdf").exists());
}

#[test]
fn cleanup_estimates_whole_documents_protects_open_base_and_checks_again_on_commit() {
    let sample = Sample::new();
    let first = sample.add(0);
    sample.add(1);
    sample.add(2);
    let mut home = catalog::Catalog::default();
    let rows = live(&mut home);
    let input = EditInput::prepare(rows.last().unwrap(), |_| Ok(vec![1,2,3,255])).unwrap();
    let edit = Edit::open(&input.identity, &[], 1, 1, std::ptr::null_mut(), 0).unwrap();
    fs::write(version(&first,2), &sample.1).unwrap();
    let list = home.listing(directory(false).unwrap(),true).unwrap();
    let id = list.directory.unwrap();
    let all = list.items;
    let protected = Cleanup::preview(id.clone(),all.clone(),None).unwrap();
    assert_eq!(protected.blocked(),1);
    assert_eq!(protected.versions(),2);
    assert_eq!(protected.bytes(),2*sample.1.len() as u64);
    assert!(!all.last().unwrap().remove());
    drop(edit);
    let oldest = Cleanup::preview(id.clone(),all.clone(),Some(1)).unwrap();
    assert_eq!(oldest.items().len(),1);
    assert_eq!(oldest.versions(),2);
    assert_eq!(oldest.bytes(),2*sample.1.len() as u64);
    let late = Edit::open(&input.identity, &[], 1, 1, std::ptr::null_mut(), 0).unwrap();
    assert!(oldest.clone().remove().is_empty());
    drop(late);
    fs::write(version(&first,3), &sample.1).unwrap();
    assert!(oldest.remove().is_empty());
    assert_eq!(live(&mut home).len(),3);
    let latest = live(&mut home);
    let wrong = DirectoryId {index: id.index.wrapping_add(1), ..id.clone()};
    assert!(Cleanup::preview(wrong, latest.clone(),None).is_err());
    let approved = Cleanup::preview(id,latest,Some(1)).unwrap();
    assert_eq!(approved.versions(),3);
    assert_eq!(approved.remove().len(),1);
    assert_eq!(live(&mut home).len(),2);
    assert!(!first.exists() && !version(&first,2).exists() && !version(&first,3).exists());
}

#[test]
fn file_export_cannot_replace_a_managed_version() {
    let sample = Sample::new();
    let path = sample.add(1);
    assert!(managed_name(&path));
    assert!(managed_name(&version(&path, 2)));
    assert!(!managed_name(&sample.0.join("HN1-note.png")));
    assert!(!managed_name(&sample.0.parent().unwrap().join(path.file_name().unwrap())));
}
