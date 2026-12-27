use super::*;
use std::sync::atomic::AtomicBool;

fn side(item: &Item, text: &str) {
    let mut bytes = b"HTX1".to_vec();
    bytes.extend(item.bytes.to_le_bytes());
    bytes.extend(item.file.modified.to_le_bytes());
    bytes.extend((text.encode_utf16().count() as u32).to_le_bytes());
    bytes.extend(text.as_bytes());
    fs::write(item.path("ocr").unwrap(), bytes).unwrap();
}

fn library(n: usize) -> (Sample, Vec<Item>) {
    let sample = Sample::new();
    for i in 0..n {
        sample.add(i);
    }
    let mut cat = catalog::Catalog::default();
    let mut items = live(&mut cat);
    for (i, item) in items.iter_mut().enumerate() {
        let text = match i {
            0 => "demo-target a b 中",
            1..=9 => "demo-group",
            _ => "a b 中 group",
        };
        side(item, text);
        item.ocr = Ocr::Done(text.encode_utf16().count());
    }
    (sample, items)
}

fn run(items: &[Item], query: &str, previous: Option<OcrSearch>) -> OcrSearch {
    OcrSearch::run(items, query.to_owned(), previous, &AtomicBool::new(false)).unwrap()
}

fn same_as_full(items: &[Item], query: &str, result: &OcrSearch) {
    let mut full: Vec<_> = items
        .iter()
        .filter(|i| i.matches_ocr(query))
        .map(Item::ocr_token)
        .collect();
    let mut narrowed: Vec<_> = result.hits().collect();
    full.sort_unstable();
    narrowed.sort_unstable();
    assert_eq!(full, narrowed);
}

#[test]
fn appending_only_skips_proven_misses_with_the_same_rules() {
    for n in [200, 1000] {
        let (_sample, items) = library(n);
        let mut previous = None;
        for (query, reads) in [
            ("demo", n),
            ("demo-", 10),
            ("demo-t", 10),
            ("demo", n),
            ("g", n),
            ("gr", n),
            ("a", n),
            ("ab", n - 9),
            ("ab中", n),
            ("ab 中", n),
            ("ab 中x", n - 9),
        ] {
            let delay = OcrSearch::delay_ms(previous.as_ref(), query, &items);
            assert_eq!(delay, if reads <= 32 { 32 } else { 160 }, "{query}");
            let result = run(&items, query, previous);
            same_as_full(&items, query, &result);
            assert!(!result.partial());
            assert_eq!(result.reads, reads, "{query}");
            previous = Some(result);
        }
    }
}

#[test]
fn incomplete_input_is_not_a_reusable_exclusion() {
    let (_sample, mut items) = library(6);
    for (i, item) in items.iter_mut().enumerate().take(2) {
        item.ocr_scope = Some(OcrScope {
            original: (20, 20),
            sampled: if i == 0 { (10, 10) } else { (20, 20) },
            truncated: i == 1,
            careful: false,
        });
    }
    let prior = run(&items, "miss", None);
    let longer = run(&items, "missed", Some(prior));
    assert_eq!(longer.reads, 2);
    assert!(!longer.partial());
}

#[test]
fn same_name_rewrite_bad_index_cancel_and_root_switch_are_conservative() {
    let (sample, mut items) = library(48);
    let mut gap = run(&items, "demo", None);
    gap.lose_notifications();
    let verified = run(&items, "demo-", Some(gap));
    assert_eq!(verified.reads, 48);
    same_as_full(&items, "demo-", &verified);
    let prev = run(&items, "demo", None);
    side(&items[20], "demo-group");
    let next = run(&items, "demo-g", Some(prev));
    same_as_full(&items, "demo-g", &next);
    assert_eq!(next.hits().count(), 10);
    let side_path = items[25].path("ocr").unwrap();
    let mut corrupt = fs::read(&side_path).unwrap();
    corrupt[24] = 0xff;
    fs::write(&side_path, corrupt).unwrap();
    let partial = run(&items, "demo-gr", Some(next));
    assert!(partial.partial());
    side(&items[25], "demo-group");
    let repaired = run(&items, "demo-gro", Some(partial));
    assert_eq!(repaired.reads, 48);
    assert_eq!(repaired.hits().count(), 11);
    assert!(
        OcrSearch::run(
            &items,
            "demo-grou".into(),
            Some(repaired),
            &AtomicBool::new(true)
        )
        .is_none()
    );
    let prior = run(&items, "demo", None);
    let path = items[0].path("png").unwrap();
    fs::write(&path, b"new").unwrap();
    let replaced = run(&items, "demo-", Some(prior));
    assert!(replaced.partial());
    assert!(!replaced.hits().any(|id| id == items[0].ocr_token()));
    items.remove(0);
    let prior = run(&items, "demo", None);
    let other = sample.0.join("other");
    fs::create_dir(&other).unwrap();
    ROOT.set(Some(other));
    let switched = run(&items, "demo-", Some(prior));
    assert!(switched.partial());
    assert_eq!(switched.hits().count(), 0);
    ROOT.set(Some(sample.0.clone()));
}

#[test]
#[ignore = "Release timing of file identity checks and actual OCR body reads"]
fn paired_text_search() {
    for n in [200, 1000] {
        let (_sample, items) = library(n);
        for i in 0..35 {
            let initial = run(&items, "demo", None);
            let delay = OcrSearch::delay_ms(Some(&initial), "demo-t", &items);
            let mut prior = Some(initial);
            let mut elapsed = [0, 0];
            let mut hits = [Vec::new(), Vec::new()];
            let mut reads = [0, 0];
            for index in [i % 2, 1 - (i % 2)] {
                let previous = if index == 1 { prior.take() } else { None };
                let now = Instant::now();
                let result = run(&items, "demo-t", previous);
                elapsed[index] = now.elapsed().as_micros();
                reads[index] = result.reads;
                hits[index] = result.hits().collect();
                assert!(!result.partial());
            }
            assert_eq!(hits[0], hits[1]);
            assert_eq!(hits[1].len(), 1);
            assert_eq!(reads, [n, 10]);
            if i >= 3 {
                println!("ocr,{n},{},{},{},{delay}", i - 2, elapsed[0], elapsed[1]);
            }
        }
    }
}
