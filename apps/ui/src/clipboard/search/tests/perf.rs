//! Opt-in Release timings. Use the actual reader, encrypted originals and
//! archive witness. A first result also requires a filtered list and counts.
use super::*;

fn measure(sample: &Samples, name: &str, query: &str, warmup: usize, rounds: usize) {
    let n = sample.saved.len();
    let stop = AtomicBool::new(false);
    let expected = sample
        .reference
        .filter_view(query, Category::All, false, |_| false);
    for round in 0..warmup + rounds {
        Record::take_original_reads();
        let start = Instant::now();
        let records = sample.saved.records(Category::All, false);
        let (mut reader, watch) = Reader::start(records, query, &stop, None);
        let watch = watch.unwrap();
        let mut results = Results::default();
        let mut first = None;
        let mut first_reads = 0;
        while let Some(batch) = reader.next_batch() {
            if batch.finished {
                assert!(watch.unchanged());
            }
            results.merge(batch.results);
            let shown = sample
                .saved
                .filter_view(query, Category::All, false, |id| results.ids.contains(&id));
            if first.is_none() && !shown.0.is_empty() {
                first = Some(start.elapsed().as_micros());
                first_reads = Record::take_original_reads();
            }
            if batch.finished {
                let total = start.elapsed().as_micros();
                let reads = first_reads + Record::take_original_reads();
                assert!(!results.failed);
                assert_eq!(shown, expected, "{name}");
                assert_eq!(first.is_some(), !expected.0.is_empty());
                if round >= warmup {
                    let first = first.map(|value| value.to_string()).unwrap_or_default();
                    let count = shown.0.len();
                    println!(
                        "search,{n},{name},{round},{count},{first_reads},{reads},{first},{total}"
                    );
                }
            }
        }
    }
}

#[test]
#[ignore = "Release first search with encrypted mixed, last and no matches"]
fn primary() {
    for n in [500, 5000] {
        measure(&mixed(n, true), "mixed", "find me", 3, 32);
        let archive = sparse(n);
        measure(&archive, "last", "稀有目标", 2, 8);
        measure(&archive, "none", "稀有稀有", 2, 8);
    }
}

#[test]
#[ignore = "Release timings for collisions, long records and Unicode"]
fn edge_cases() {
    let n = 5000;
    let rows = |other: &str, target: &str| {
        Samples::new(
            (0..n).map(|i| {
                let suffix = if i + 1 == n { target } else { other };
                Content::Text(format!("{} {i} {suffix}", "存档文本".repeat(36)))
            }),
            true,
        )
    };
    measure(
        &rows("稀有/有目/目标", "稀有目标"),
        "scattered",
        "稀有目标",
        1,
        3,
    );
    measure(&rows("标有目稀", "稀有目标"), "single", "稀", 1, 3);
    measure(&rows("Σİ Ω", "ΟΣ İΩ"), "unicode", "ος i\u{307}ω", 1, 3);
    let paths = Samples::new(
        (0..n).map(|i| {
            let tail = if i + 1 == n {
                "稀有目标"
            } else {
                "标有目稀"
            };
            Content::Files(vec![
                format!("Z:\\demo\\{i}.txt"),
                format!("Z:\\test\\{tail}\\{i}.txt"),
            ])
        }),
        true,
    );
    measure(&paths, "paths", "稀有目标", 1, 3);
    drop(paths);
    let mut seed = 350u32;
    for len in [160, 512, 2048] {
        let sample = Samples::new(
            (0..n).map(|i| {
                let mut text = String::with_capacity(3 * len + 12);
                for _ in 0..len {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    text.push(char::from_u32(0x4e00 + (seed >> 21)).unwrap());
                }
                if i % 500 == 499 {
                    text.push_str("稀有目标");
                }
                Content::Text(text)
            }),
            true,
        );
        measure(&sample, &format!("varied{len}"), "稀有目标", 1, 3);
    }
}
