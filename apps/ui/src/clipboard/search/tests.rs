use super::*;
use crate::clipboard::formats::Bitmap;
use history::archive::samples::Samples;
use std::time::Instant;

fn mixed(n: usize, disk: bool) -> Samples {
    Samples::new(
        (0..n).map(|i| match i % 5 {
            0 => Content::Text(format!("row {i} find me 合成内容")),
            1 => Content::Files(vec![
                format!("Z:\\demo\\file-{i}.txt"),
                format!("Z:\\find me\\second-{i}.txt"),
            ]),
            2 => Content::Text(format!("https://example.invalid/find/{i}")),
            3 => Content::Image(Bitmap::from_session_pixels(1, 1, vec![2, 3, 9, 0]).unwrap()),
            _ => Content::Text(format!("{} {i} find me a\tb Σ ΟΣ İΩ 词", "x".repeat(168))),
        }),
        disk,
    )
}

#[test]
fn staged_results_match_full_text_with_real_controls_and_unicode() {
    for n in [500, 5000] {
        let sample = mixed(n, false);
        for term in [
            "find",
            "find me",
            "a b",
            "a\tb",
            "合成",
            "οσ",
            "ος",
            "i\u{307}ω",
            "second-",
            "file-",
            "无此记录",
            "图片",
        ] {
            let stop = AtomicBool::new(false);
            let mut reader = Reader::new(sample.saved.records(Category::All, false), term, &stop);
            let mut collected = Results::default();
            let mut sent = 0;
            while let Some(batch) = reader.next_batch() {
                sent += 1;
                collected.merge(batch.results);
                assert!(collected.hits.len() <= grid::VIEW && !collected.failed);
                if batch.finished {
                    assert_eq!(reader.records.len(), 0);
                }
            }
            assert!(sent <= 5);
            for category in Category::TABS {
                for pinned in [true, false] {
                    let expected = sample
                        .reference
                        .filter_view(term, category, pinned, |_| false);
                    let actual = sample
                        .saved
                        .filter_view(term, category, pinned, |id| collected.ids.contains(&id));
                    assert_eq!(expected, actual, "{term} at {n}");
                }
            }
        }
    }
}

#[test]
fn prioritize_current_tab_and_pins_stop_before_reading_the_tail() {
    let sample = mixed(500, false);
    let records = sample.saved.records(Category::Files, true);
    assert_eq!(records[0].0, 2);
    let stop = AtomicBool::new(false);
    let mut reader = Reader::new(records, "find me", &stop);
    let first = reader.next_batch().unwrap();
    assert!(first.results.ids.contains(&2));
    assert!(!first.finished);
    assert!(reader.records.len() >= 350);
    stop.store(true, Ordering::Release);
    assert!(reader.next_batch().is_none());
    let ids: Vec<_> = sample
        .saved
        .records(Category::Link, false)
        .iter()
        .take(4)
        .map(|r| r.0)
        .collect();
    assert_eq!(ids, [3, 8, 13, 18]);
}

#[test]
fn invalid_encrypted_tail_is_reported_without_losing_verified_matches() {
    let mut sample = mixed(100, true);
    sample.corrupt(100);
    let stop = AtomicBool::new(false);
    let mut reader = Reader::new(sample.saved.records(Category::All, false), "find me", &stop);
    let first = reader.next_batch().unwrap();
    assert!(first.results.ids.contains(&1) && !first.results.failed);
    sample.saved.remove(1);
    let mut all = first.results;
    while let Some(batch) = reader.next_batch() {
        all.merge(batch.results);
    }
    assert!(all.failed && !all.ids.contains(&100));
    let (rows, _) = sample
        .saved
        .filter_view("find me", Category::All, false, |id| all.ids.contains(&id));
    assert!(!rows.contains(&1));
    assert!(rows.contains(&2));
}

#[test]
#[ignore = "Release timing of generated local archive files"]
fn paired_first_slice() {
    for n in [500, 5000] {
        let sample = mixed(n, true);
        let query = "find me";
        let expected = sample
            .reference
            .filter_view(query, Category::All, false, |_| false);
        for i in 0..35 {
            let mut elapsed = [0; 3];
            for staged in [i % 2 == 0, i % 2 != 0] {
                let stop = AtomicBool::new(false);
                let now = Instant::now();
                let mut reader =
                    Reader::new(sample.saved.records(Category::All, false), query, &stop);
                let mut out = Results::default();
                let mut first = true;
                while let Some(batch) = reader.next_batch() {
                    out.merge(batch.results);
                    if staged || batch.finished {
                        let shown = sample
                            .saved
                            .filter_view(query, Category::All, false, |id| out.ids.contains(&id));
                        if first {
                            assert!(!shown.0.is_empty());
                            elapsed[usize::from(staged)] = now.elapsed().as_micros();
                            first = false;
                        }
                        if batch.finished {
                            if staged {
                                elapsed[2] = now.elapsed().as_micros();
                            }
                            assert_eq!(shown, expected);
                        }
                    }
                }
                assert!(!out.failed);
            }
            if i >= 3 {
                println!(
                    "clipboard,{n},{},{},{},{}",
                    i - 2,
                    elapsed[0],
                    elapsed[1],
                    elapsed[2]
                );
            }
        }
    }
}
