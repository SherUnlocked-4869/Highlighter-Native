use super::*;
use crate::table::{grid, selection::Rect, tests::cell, xlsx};

fn at(row: usize, col: usize) -> Pos {
    Pos { row, col }
}

#[test]
fn spans_never_remove_recognized_origins_across_width_and_height() {
    let mut flagged = 0;
    for right in 80..220 {
        for bottom in 20..110 {
            let table = grid(vec![
                cell("A001", 10., 0., right as f32, bottom as f32),
                cell("10", 220., 10., 290., 25.),
                cell("B002", 10., 55., 80., 70.),
                cell("20", 220., 55., 290., 70.),
                cell("C003", 10., 110., 80., 125.),
                cell("30", 220., 110., 290., 125.),
            ])
            .unwrap();
            let all = Rect {
                first: at(0, 0),
                last: at(2, 1),
            };
            assert_eq!(
                table.tsv(all).unwrap().value,
                "A001\t10\r\nB002\t20\r\nC003\t30",
                "{right} × {bottom}"
            );
            assert!(table.merges.is_empty());
            if !table.review.issues.is_empty() {
                flagged += 1;
            }
        }
    }
    assert_eq!(flagged, 9720);
}

#[test]
fn crossing_on_an_empty_cell_removes_both_merges_and_preserves_sensitive_text() {
    let table = grid(vec![
        cell("001", 10., 10., 80., 25.),
        cell("Tall", 220., 0., 290., 90.),
        cell("C", 430., 10., 500., 25.),
        cell("Wide", 10., 55., 290., 70.),
        cell("=1+2", 430., 55., 500., 70.),
        cell("G", 10., 110., 80., 125.),
        cell("H", 220., 110., 290., 125.),
        cell("I", 430., 110., 500., 125.),
    ])
    .unwrap();
    assert!(table.merges.is_empty());
    assert_eq!(table.review.issues.len(), 2);
    assert_eq!(table.review.issues[&at(0, 1)], Reason::Cross);
    assert_eq!(table.review.issues[&at(1, 0)], Reason::Cross);
    let tsv = table
        .tsv(Rect {
            first: at(0, 0),
            last: at(2, 2),
        })
        .unwrap();
    assert_eq!(tsv.value, "001\tTall\tC\r\nWide\t\t=1+2\r\nG\tH\tI");
    assert!(tsv.formula);
    let xml = xlsx::encode(&table);
    let xml = String::from_utf8_lossy(&xml);
    assert!(!xml.contains("<mergeCells"));
    assert!(!xml.contains("<f>"));
    assert!(xml.contains("=1+2") && xml.contains("001"));
    let clip = table
        .selected_table(Rect {
            first: at(1, 0),
            last: at(1, 0),
        })
        .unwrap();
    let bytes = xlsx::encode(&clip);
    let slice = String::from_utf8_lossy(&bytes);
    assert!(slice.contains("Wide") && !slice.contains("Tall") && !slice.contains("=1+2"));
}

#[test]
fn joined_segments_and_unique_column_checks_are_independent() {
    let table = grid(vec![
        cell("ID", 10., 10., 34., 25.),
        cell("A", 36., 10., 70., 25.),
        cell("20", 220., 10., 290., 25.),
        cell("001", 10., 55., 80., 70.),
        cell("20", 220., 55., 290., 70.),
        cell("001", 10., 110., 80., 125.),
        cell("30", 220., 110., 290., 125.),
        cell("40", 220., 155., 290., 170.),
    ])
    .unwrap();
    assert_eq!(table.get(at(0, 0)), "ID A");
    assert_eq!(table.review.issues[&at(0, 0)], Reason::Joined);
    let issues = column(&table, 0);
    assert_eq!(issues.len(), 3);
    assert_eq!(issues[&at(1, 0)], Reason::Duplicate);
    assert_eq!(issues[&at(2, 0)], Reason::Duplicate);
    assert_eq!(issues[&at(3, 0)], Reason::Empty);
    assert_eq!(table.review.issues.len(), 1);
}

#[test]
fn samples_are_bounded_map_both_orientations_and_honor_cancellation() {
    let pixels = [[1u8; 4], [2; 4], [3; 4], [4; 4]].concat();
    for (bottom_up, expected) in [(true, 3), (false, 1)] {
        let mut review = Review::default();
        review.bounds.insert(at(0, 0), [0, 0, 2, 2]);
        review.sample(2, 2, &pixels, bottom_up, &AtomicBool::new(false));
        let patch = &review.samples[&at(0, 0)];
        assert_eq!((patch.w, patch.h), (2, 2));
        assert_eq!(patch.bgra[0], expected);
    }
    let mut review = Review::default();
    for row in 0..1000 {
        review.bounds.insert(at(row, 0), [0, 0, 240, 48]);
    }
    review.sample(
        240,
        48,
        &vec![0; 240 * 48 * 4],
        false,
        &AtomicBool::new(false),
    );
    assert!(review.samples.len() < 1000);
    assert!(review.samples.values().map(|s| s.bgra.len()).sum::<usize>() <= 2 * 1024 * 1024);
    let mut review = Review::default();
    review.bounds.insert(at(0, 0), [0, 0, 2, 2]);
    review.sample(2, 2, &pixels, false, &AtomicBool::new(true));
    assert!(review.samples.is_empty());
}
