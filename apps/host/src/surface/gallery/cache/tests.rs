use super::super::{tests::ROOT, thumbnail::PngFixture};
use super::*;
use std::time::Instant;

fn sample() -> PngFixture {
    let mut png = Vec::new();
    save::encode_frame(
        (16, 8, &[44, 88, 22, 255].repeat(128)),
        false,
        true,
        &mut png,
    )
    .unwrap();
    PngFixture::new(16, 8, &png)
}

fn path(item: &Item) -> PathBuf {
    item.folder
        .path
        .join(DIR)
        .join(item.id())
        .with_extension("hnp")
}

fn list() -> Vec<Item> {
    catalog::Catalog::default()
        .list(directory(false).unwrap(), true)
        .unwrap()
}

#[test]
fn first_paint_miss_leaves_generation_and_sidecars_to_the_caller() {
    let f = sample();
    let file = path(&f.item);
    let small = f.path.with_extension("thumb");
    let sidecar = thumbnail(1, 1, &[1, 2, 3, 255], false, true);
    fs::write(&small, &sidecar).unwrap();
    assert!(f.item.thumbnail().is_some());
    assert!(f.item.cached_thumbnail(8, 4, || false).is_none());
    assert!(f.item.generate_thumbnail(8, 4, || true).is_none());
    assert!(!file.parent().unwrap().exists());

    let tile = f.item.generate_thumbnail(8, 4, || false).unwrap();
    let original = stamp(&file).unwrap();
    assert!(f.item.cached_thumbnail(8, 4, || true).is_none());
    assert!(f.item.cached_thumbnail(4, 2, || false).is_none());
    assert_eq!(f.item.cached_thumbnail(12, 4, || false).unwrap(), tile);
    assert_eq!(stamp(&file).unwrap(), original);

    fs::write(&file, b"invalid").unwrap();
    assert!(f.item.cached_thumbnail(8, 4, || false).is_none());
    assert_eq!(fs::read(&file).unwrap(), b"invalid");
    assert_eq!(fs::read(small).unwrap(), sidecar);
}

#[test]
fn reopening_needs_no_png_pixels_and_never_rewrites_a_hit() {
    let f = sample();
    assert!(!path(&f.item).exists());
    f.item.preview_overview(8, || false).unwrap();
    assert!(!path(&f.item).exists());
    let cold = f.item.scaled_thumbnail(8, 4, || false).unwrap();
    let original = stamp(&path(&f.item)).unwrap();
    let reloaded = list().pop().unwrap();
    // Deny reading PNG contents while still permitting the attributes-only
    // identity probes. The old path cannot render but the disk hit can.
    let lock = fs::File::options()
        .read(true)
        .share_mode(0)
        .open(&f.path)
        .unwrap();
    assert!(reloaded.preview_overview(8, || false).is_none());
    assert!(reloaded.generate_thumbnail(8, 4, || false).is_none());
    assert_eq!(reloaded.cached_thumbnail(8, 4, || false).unwrap(), cold);
    assert_eq!(reloaded.scaled_thumbnail(8, 4, || false).unwrap(), cold);
    assert_eq!(stamp(&path(&f.item)).unwrap(), original);
    drop(lock);
    assert!(read(&reloaded, 4, 2, &|| false).is_none());
    reloaded.scaled_thumbnail(4, 2, || false).unwrap();
    assert!(read(&reloaded, 8, 4, &|| false).is_none());
    assert!(read(&reloaded, 4, 2, &|| false).is_some());
    assert_eq!(
        fs::read_dir(path(&f.item).parent().unwrap())
            .unwrap()
            .count(),
        1
    );
}

#[test]
fn invalid_entries_and_same_name_replacement_are_never_displayed() {
    let f = sample();
    let tile = || f.item.scaled_thumbnail(8, 4, || false).unwrap();
    let good = tile();
    let file = path(&f.item);
    let mut bad = fs::read(&file).unwrap();
    *bad.last_mut().unwrap() ^= 1;
    for bytes in [&bad[..12], &bad] {
        fs::write(&file, bytes).unwrap();
        assert!(read(&f.item, 8, 4, &|| false).is_none());
        assert_eq!(tile(), good);
        assert_eq!(read(&f.item, 8, 4, &|| false).unwrap(), good.2);
    }
    fs::File::create(&file)
        .unwrap()
        .set_len((OVERHEAD + codec::MAX_PAYLOAD + 1) as u64)
        .unwrap();
    assert!(read(&f.item, 8, 4, &|| false).is_none());
    assert_eq!(tile(), good);
    let mut png = vec![];
    save::encode_frame(
        (16, 8, &[23, 56, 98, 255].repeat(128)),
        false,
        true,
        &mut png,
    )
    .unwrap();
    fs::rename(&f.path, f.path.with_extension("old")).unwrap();
    fs::write(&f.path, &png).unwrap();
    let next = list().pop().unwrap();
    assert!(read(&next, 8, 4, &|| false).is_none());
    assert!(next.cached_thumbnail(8, 4, || false).is_none());
    assert!(f.item.cached_thumbnail(8, 4, || false).is_none());
    assert!(f.item.scaled_thumbnail(8, 4, || false).is_none());
    assert_ne!(next.scaled_thumbnail(8, 4, || false).unwrap(), good);
    assert!(!f.item.remove());
    assert!(path(&next).exists());
}

#[test]
fn deletion_claims_every_revision_and_never_resurrects_late_results() {
    let f = sample();
    let mut cached = f.item.scaled_thumbnail(8, 4, || false).unwrap();
    let revision = f
        .path
        .with_file_name(format!("{}-v00000002.png", f.item.id()));
    fs::copy(&f.path, &revision).unwrap();
    let head = list().pop().unwrap();
    head.scaled_thumbnail(8, 4, || false).unwrap();
    let live = path(&head);
    let old = path(&f.item);
    assert!(live.exists() && old.exists());
    let held = fs::File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&old)
        .unwrap();
    assert!(!head.remove());
    assert!(revision.exists() && f.path.exists());
    drop(held);
    assert!(head.remove());
    assert!(!revision.exists() && !f.path.exists() && !old.exists() && !live.exists());
    assert!(store(&head, 8, 4, &mut cached.2, &|| false).is_none());
    assert!(!live.exists());
}

#[test]
fn cancelled_or_deleting_during_encoding_cannot_publish() {
    let f = sample();
    let mut pixels = f.item.preview_overview(8, || false).unwrap().2;
    let calls = std::cell::Cell::new(0);
    assert!(
        store(&f.item, 8, 4, &mut pixels, &|| {
            calls.set(calls.get() + 1);
            calls.get() > 1
        })
        .is_none()
    );
    assert!(!path(&f.item).exists());
    let item = f.item.clone();
    let root = item.folder.path.clone();
    let fired = std::cell::Cell::new(false);
    let result = store(&item, 8, 4, &mut pixels, &|| {
        if fired.replace(true) {
            let item = item.clone();
            let root = root.clone();
            thread::spawn(move || {
                ROOT.set(Some(root));
                assert!(item.remove());
            })
            .join()
            .unwrap();
        }
        false
    });
    assert!(result.is_none());
    assert!(!f.path.exists() && !path(&item).exists());
}

#[test]
fn trimming_and_automatic_retention_purge_only_their_own_files() {
    let f = sample();
    let versions: Vec<_> = (2..=20).collect();
    for v in &versions {
        fs::copy(
            &f.path,
            f.path
                .with_file_name(format!("{}-v{v:08}.png", f.item.id())),
        )
        .unwrap();
    }
    let head = list().pop().unwrap();
    let retired = head.preview_at(1).unwrap();
    retired.scaled_thumbnail(8, 4, || false).unwrap();
    head.scaled_thumbnail(8, 4, || false).unwrap();
    let foreign = path(&head).with_file_name("foreign.hnp");
    fs::write(&foreign, b"keep").unwrap();
    head.trim(&versions, 1);
    assert!(!path(&retired).exists() && path(&head).exists());
    assert!(retired.original().is_none());
    let added = f
        .path
        .with_file_name("HN1-00000000000000000002-20261220000000-region-16-8.png");
    fs::copy(&f.path, &added).unwrap();
    catalog::Catalog::default()
        .retain(directory(false).unwrap(), &added, 1, None)
        .unwrap();
    assert!(!path(&head).exists() && !f.path.exists() && added.exists());
    assert_eq!(fs::read(foreign).unwrap(), b"keep");
}

#[test]
fn batch_then_clear_preserves_failed_and_unselected_items() {
    let f = sample();
    for i in 2..=24 {
        let name = format!("HN1-{i:020}-20261220000000-region-16-8.png");
        fs::copy(&f.path, f.path.with_file_name(name)).unwrap();
    }
    let items = list();
    assert_eq!(items.len(), 24);
    for item in &items {
        item.scaled_thumbnail(8, 4, || false).unwrap();
        assert!(path(item).exists());
    }
    let held = fs::File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path(&items[3]))
        .unwrap();
    for (index, item) in items.iter().take(12).enumerate() {
        assert_eq!(item.remove(), index != 3);
    }
    drop(held);
    for (index, item) in items.iter().enumerate() {
        let kept = index == 3 || index >= 12;
        assert_eq!(item.original().is_some(), kept);
        assert_eq!(path(item).exists(), kept);
    }
    let left = list();
    assert_eq!(left.len(), 13);
    assert!(left.iter().all(Item::remove));
    assert!(list().is_empty());
    assert_eq!(
        fs::read_dir(f.item.folder.path.join(DIR)).unwrap().count(),
        0
    );
}

#[test]
fn external_removals_are_reconciled_without_touching_other_namespaces() {
    for cold in [false, true] {
        let f = sample();
        let tile = path(&f.item);
        f.item.scaled_thumbnail(8, 4, || false).unwrap();
        let foreign =
            tile.with_file_name(format!("HN2-{}-{}.hnp", "a".repeat(32), &f.item.id()[4..]));
        fs::write(&foreign, b"foreign").unwrap();
        let mut home = catalog::Catalog::default();
        if !cold {
            home.list(directory(false).unwrap(), false).unwrap();
        }
        assert!(tile.exists());
        fs::remove_file(&f.path).unwrap();
        assert!(
            home.list(directory(false).unwrap(), false)
                .unwrap()
                .is_empty()
        );
        assert!(!tile.exists());
        assert_eq!(fs::read(&foreign).unwrap(), b"foreign");
    }
}

#[test]
fn cache_name_collision_never_blocks_preview_or_deletion() {
    let f = sample();
    let foreign = f.item.folder.path.join(DIR);
    fs::write(&foreign, b"user file").unwrap();
    assert!(f.item.scaled_thumbnail(8, 4, || false).is_some());
    assert!(f.item.remove());
    assert_eq!(fs::read(foreign).unwrap(), b"user file");
}

fn grid_pixels(w: usize, h: usize) -> Vec<u8> {
    let mut pixels = vec![255; w * h * 4];
    for (i, p) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = (i % w, i / w);
        if x % 96 == 4 || y % 28 == 2 || ((x / 100 + y / 28) % 5 <= 2 && x % 11 < 3 && y % 28 < 17)
        {
            *p = [18, 22, 29, 255];
        }
    }
    pixels
}

#[test]
#[ignore = "synthetic release timing, run separately"]
fn first_view_cost() {
    const COUNT: usize = 12;
    let (w, h) = (1920, 1080);
    let pixels = grid_pixels(w, h);
    let small = thumbnail(w, h, &pixels, false, true);
    let mut png = vec![];
    save::encode_frame((w as u32, h as u32, &pixels), false, true, &mut png).unwrap();
    drop(pixels);
    let f = PngFixture::new(w as u32, h as u32, &png);
    fs::write(f.path.with_extension("thumb"), &small).unwrap();
    for i in 2..=COUNT {
        let name = format!("HN1-{i:020}-20261220000000-region-{w}-{h}.png");
        let file = f.path.with_file_name(name);
        fs::write(&file, &png).unwrap();
        fs::write(file.with_extension("thumb"), &small).unwrap();
    }
    let items = list();
    assert_eq!(items.len(), COUNT);
    for item in &items {
        item.generate_thumbnail(456, 237, || false).unwrap();
    }
    // Compare the two file-read sequences only. No GPUI timers, paints or uploads.
    let mut stats = [vec![], vec![]];
    for n in 0..32 {
        for pass in 0..2 {
            let old = (pass + n) % 2 == 1;
            let start = Instant::now();
            if old {
                for item in &items {
                    std::hint::black_box(item.thumbnail().unwrap());
                }
            }
            for item in &items {
                std::hint::black_box(item.cached_thumbnail(456, 237, || false).unwrap());
            }
            if n >= 2 {
                stats[usize::from(old)].push(start.elapsed().as_micros());
            }
        }
    }
    for (label, mut us) in ["cache first", "sidecars then cache"]
        .into_iter()
        .zip(stats)
    {
        us.sort_unstable();
        eprintln!("{label}: {COUNT} tiles, us p50={} p95={}", us[14], us[28]);
    }
    eprintln!("sidecar bytes avoided: {}", small.len() * COUNT);
}

#[test]
#[ignore = "synthetic release timing, run separately"]
fn tile_reopen_cost() {
    // Report aggregate kernel + user CPU for a batch. Single calls are
    // shorter than the scheduler's accounting interval.
    fn cpu_us() -> u64 {
        use windows_sys::Win32::{
            Foundation::FILETIME,
            System::Threading::{GetCurrentThread, GetThreadTimes},
        };
        let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
        assert_ne!(
            unsafe {
                GetThreadTimes(
                    GetCurrentThread(),
                    &mut start,
                    &mut end,
                    &mut kernel,
                    &mut user,
                )
            },
            0
        );
        let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
        (ticks(kernel) + ticks(user)) / 10
    }
    for (w, h) in [(1920, 1080), (3840, 2160)] {
        let pixels = grid_pixels(w as usize, h as usize);
        let mut png = vec![];
        save::encode_frame((w, h, &pixels), false, true, &mut png).unwrap();
        drop(pixels);
        let f = PngFixture::new(w, h, &png);
        let expected = f.item.preview_overview(421, || false).unwrap();
        let file = path(&f.item);
        let mut stats = [(0, 0, 0); 3];
        for (n, result) in stats.iter_mut().enumerate() {
            let mut times = Vec::with_capacity(100);
            let mut started = 0;
            for i in 0..102 {
                if i == 2 {
                    started = cpu_us();
                }
                if n == 1 {
                    let _ = fs::remove_file(&file);
                }
                let start = Instant::now();
                let image = if n == 0 {
                    f.item.preview_overview(421, || false)
                } else {
                    f.item.scaled_thumbnail(456, 237, || false)
                }
                .unwrap();
                let us = start.elapsed().as_micros();
                assert_eq!(image, expected);
                if i >= 2 {
                    times.push(us);
                }
            }
            let cpu = cpu_us() - started;
            times.sort_unstable();
            *result = (times[49], times[94], cpu);
        }
        eprintln!(
            "{w}x{h} png={} cache={} us (p50,p95,cpu100) [png,cold,hit]={stats:?}",
            png.len(),
            fs::metadata(file).unwrap().len()
        );
    }
}
