use super::*;
use crate::clipboard::formats::Bitmap;
use history::archive::samples::Samples;
use std::time::Instant;
mod perf;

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
    for (n, disk) in [(500, false), (5000, false), (55, true)] {
        let sample = mixed(n, disk);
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
fn spaces_in_a_summary_are_exact_only_with_a_matching_full_text_fingerprint() {
    let sample = Samples::new(
        [
            Content::Text("find me".into()),
            Content::Text("find\tme fi in nd d / me".into()),
            Content::Text(format!("find me{}", "x".repeat(110))),
            Content::Files(vec![r"Z:\demo\find me".into()]),
            Content::Text("ΟΣ".into()),
        ],
        true,
    );
    let rows = sample.saved.records(Category::All, false);
    for ((_, record), (term, expected, reads)) in rows.iter().zip([
        ("find me", true, 0),
        ("find me", false, 1),
        ("find me", true, 1),
        ("find me", true, 1),
        ("ος", true, 0),
    ]) {
        assert!(record.possible(&SearchMask::query(term)));
        Record::take_original_reads();
        assert_eq!(find(record, term, false).unwrap().is_some(), expected);
        assert_eq!(Record::take_original_reads(), reads);
        assert_eq!(find(record, term, true).unwrap().is_some(), expected);
        assert_eq!(Record::take_original_reads(), 1);
    }
}

#[test]
fn complete_previews_obey_source_changes_and_known_failures() {
    let mut sample = Samples::new(
        (1..=8).map(|id| Content::Text(format!("find me {id}"))),
        true,
    );
    let scope = filters::Scope::for_source("other.exe");
    let stop = AtomicBool::new(false);
    let rows = |h: &History| h.records_in(Category::Text, false, &scope);
    let query = "find me";
    sample.saved.recorded(7, Some("other.exe".into()), false);
    let first = scan(rows(&sample.saved), query, &stop);
    assert_eq!(first.ids, HashSet::from([7]));
    let plan = sample
        .saved
        .removal_plan(&scope, query, Category::Text, false, |id| {
            first.ids.contains(&id)
        });
    sample.saved.recorded(7, None, false);
    sample.saved.recorded(8, Some("other.exe".into()), false);
    let next = scan(rows(&sample.saved), query, &stop);
    assert_eq!(next.ids, HashSet::from([8]));
    assert!(
        !sample
            .saved
            .remove_reviewed(&plan, &scope, query, Category::Text, false, |id| {
                next.ids.contains(&id)
            })
    );
    sample.corrupt(8);
    let saved = rows(&sample.saved);
    assert!(saved[0].1.original().is_err());
    let failed = scan(saved, query, &stop);
    assert!(failed.failed && failed.ids.is_empty());
}

#[test]
fn slow_scan_progress_is_throttled_and_does_not_delay_cancellation_or_change_matches() {
    let mut gate = Progress::default();
    for (ms, due) in [
        (0, false),
        (199, false),
        (200, true),
        (201, false),
        (399, false),
        (400, true),
    ] {
        assert_eq!(gate.due(Duration::from_millis(ms)), due);
    }
    let sample = mixed(512, false);
    let stop = AtomicBool::new(false);
    let records = || sample.saved.records(Category::All, false);
    let query = "absent";
    let mut reader = Reader::new(records(), query, &stop);
    let total = reader.records.len();
    let mut checked = 0;
    let mut found = Results::default();
    while let Some(batch) = reader.read_batch(|remaining| {
        assert!(remaining > 0 && total - remaining > checked);
        checked = total - remaining;
    }) {
        found.merge(batch.results);
    }
    assert!(checked > 0 && checked < total);
    assert!(!found.failed);
    assert_eq!(found.ids, scan(records(), query, &stop).ids);
    let mut reader = Reader::new(records(), query, &stop);
    while reader
        .read_batch(|_| stop.store(true, Ordering::Release))
        .is_some()
    {}
    assert!(stop.load(Ordering::Acquire));
    assert!(!reader.records.as_slice().is_empty());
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

fn sparse(n: usize) -> Samples {
    Samples::new(
        (0..n).map(|i| {
            let label = if i + 1 == n {
                "稀有目标"
            } else {
                "标有目稀"
            };
            Content::Text(format!("{} {i} {label}", "存档文本".repeat(36)))
        }),
        true,
    )
}

#[test]
fn cleanup_requires_current_completed_successful_results_including_final_page() {
    let samples = mixed(12, false);
    let h = &samples.saved;
    let scope = filters::Scope::default();
    let mut state = Scan::default();
    assert!(state.settled(h, "", &scope));
    assert!(!state.settled(h, "find", &scope));
    state.query = "find".to_owned();
    state.revision = h.saved_revision;
    assert!(state.settled(h, " FIND ", &scope));
    assert!(!state.settled(h, "find me", &scope));
    state.job = Some(Job {
        stop: Arc::default(),
        _task: Task::ready(()),
    });
    assert!(!state.settled(h, "find", &scope));
    state.page = state.job.take();
    assert!(!state.settled(h, "find", &scope));
    state.page = None;
    state.results.failed = true;
    assert!(!state.settled(h, "find", &scope));
    state.results.failed = false;
    state.revision += 1;
    assert!(!state.settled(h, "find", &scope));
}

#[test]
fn extensions_reuse_complete_results_but_never_stale_or_failed_rows() {
    let mut sample = sparse(91);
    let stop = AtomicBool::new(false);
    let scope = (Category::All, false);
    let rows = sample.saved.records(scope.0, scope.1);
    let results = scan(rows.clone(), "稀有", &stop);
    assert!(!results.failed);
    assert_eq!(results.ids, HashSet::from([91]));
    let mut prior = Scan {
        scope: Some(scope),
        revision: 5,
        query: "稀有".into(),
        watch: Some(Watch::start(&rows).unwrap()),
        results,
        ..Default::default()
    };
    for (term, rev, range) in [
        ("稀", 5, scope),
        ("稀有", 5, scope),
        ("稀目", 5, scope),
        ("稀有目", 6, scope),
        ("稀有目", 5, (Category::Text, false)),
        ("稀有目", 5, (Category::All, true)),
    ] {
        assert!(prior.take_candidates(term, rev, range).is_none());
    }
    prior.results.failed = true;
    assert!(prior.take_candidates("稀有目", 5, scope).is_none());
    prior.results.failed = false;
    let (reader, watch) = Reader::start(
        rows.clone(),
        "稀有目",
        &stop,
        prior.take_candidates("稀有目", 5, scope),
    );
    assert_eq!(reader.records.len(), 1);
    let found = reader.complete();
    assert_eq!(found.ids, scan(rows.clone(), "稀有目", &stop).ids);
    let (none, witness) = Reader::start(
        rows.clone(),
        "稀有目",
        &stop,
        Some((watch.unwrap(), HashSet::new())),
    );
    assert!(witness.is_some());
    assert_eq!(none.records.len(), 0);
    let watch = Watch::start(&rows).unwrap();
    let mut fresh = rows.clone();
    fresh.swap(1, 2);
    assert!(!watch.accepts(&fresh));
    let replacement = sparse(91);
    assert!(!watch.accepts(&replacement.saved.records(scope.0, scope.1)));
    sample.saved.remove(1);
    assert!(!watch.accepts(&sample.saved.records(scope.0, scope.1)));
    let mut added = rows.clone();
    added.push((92, rows[0].1.clone()));
    assert!(!watch.accepts(&added));
    prior.results = found;
    prior.query = "稀有目".into();
    prior.watch = Some(watch);
    prior.revision = sample.saved.saved_revision;
    assert!(prior.settled(&sample.saved, "稀有目", &filters::Scope::default()));
    sample.corrupt(40);
    assert!(!prior.settled(&sample.saved, "稀有目", &filters::Scope::default()));
    let changed = prior.take_candidates("稀有目", sample.saved.saved_revision, scope);
    let (all, _) = Reader::start(rows, "稀有目", &stop, changed);
    assert_eq!(all.records.len(), 91);
    assert!(all.verify);
    Record::take_original_reads();
    assert!(all.complete().failed);
    assert_eq!(Record::take_original_reads(), 91);
}

#[test]
fn pending_sources_do_not_retain_payloads_for_reuse() {
    let sample = mixed(15, false);
    assert!(Watch::start(&sample.saved.records(Category::All, false)).is_none());
    assert!(narrower("查", "查找"));
    assert!(!narrower("", "查"));
    assert!(!narrower("查", "查a"));
}

#[test]
#[ignore = "Release timings of synthetic encrypted Chinese clipboard originals"]
fn sparse_and_empty_measure_first_actionable_and_complete() {
    for n in [500, 5000] {
        let sample = sparse(n);
        let stop = AtomicBool::new(false);
        let records = || sample.saved.records(Category::All, false);
        for (kind, query, previous) in
            [("last", "稀有目标", "稀有"), ("none", "稀有稀有", "稀有稀")]
        {
            let before = scan(records(), previous, &stop);
            let expected = sample
                .reference
                .filter_view(query, Category::All, false, |_| false);
            assert_eq!(expected.0.len(), usize::from(kind == "last"));
            assert!(!before.failed);
            for round in 0..10 {
                for reuse in [round % 2 == 0, round % 2 != 0] {
                    let prior =
                        reuse.then(|| (Watch::start(&records()).unwrap(), before.ids.clone()));
                    let now = Instant::now();
                    let (mut reader, witness) = Reader::start(records(), query, &stop, prior);
                    let witness = witness.unwrap();
                    let checked = reader.records.len();
                    let mut out = Results::default();
                    let mut first = None;
                    loop {
                        let batch = reader.next_batch();
                        let finished = batch.as_ref().is_none_or(|b| b.finished);
                        if let Some(b) = batch {
                            out.merge(b.results);
                        }
                        let shown = sample
                            .saved
                            .filter_view(query, Category::All, false, |id| out.ids.contains(&id));
                        if first.is_none() && !shown.0.is_empty() {
                            first = Some(now.elapsed().as_micros());
                        }
                        if finished {
                            assert!(witness.unchanged());
                            assert!(!out.failed);
                            assert_eq!(expected, shown);
                            break;
                        }
                    }
                    let total = now.elapsed().as_micros();
                    if round >= 2 {
                        let first = first.map(|x| x.to_string()).unwrap_or_default();
                        println!("prefix,{n},{kind},{round},{reuse},{checked},{first},{total}");
                    }
                }
            }
        }
    }
}
