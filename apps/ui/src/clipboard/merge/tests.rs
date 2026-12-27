use super::*;
use history::archive::samples::Samples;
use unicode_segmentation::UnicodeSegmentation;

fn policy() -> prefs::ClipboardPolicy {
    prefs::ClipboardPolicy {
        options: prefs::TEXT,
        limits: Default::default(),
        storage: Default::default(),
        excluded: vec![],
    }
}
fn order(h: &History, ids: &[usize]) -> Order {
    let mut o = Order::default();
    for &id in ids {
        o.toggle(h.get(id).unwrap(), &policy()).unwrap();
    }
    o
}
fn read(o: &Order, h: &History) -> Result<String, &'static str> {
    o.request(h, &policy())?.read(&AtomicBool::new(false))
}

#[test]
fn page_crossings_and_reselect_keep_click_order_for_all_separators() {
    let n = grid::PAGE * 4 + 5;
    let rows = Samples::new((1..=n).map(|i| Content::Text(format!(" 值{i}🧪 "))), true);
    for h in [&rows.reference, &rows.saved] {
        let mut o = order(h, &[n, 2, 1, n, n]);
        assert_eq!(o.number(n), Some(3));
        assert_eq!(o.number(1), Some(2));
        assert_eq!(o.number(3), None);
        for (sep, value) in Separator::ALL
            .into_iter()
            .zip(["\r\n", "\r\n\r\n", " ", ","])
        {
            o.sep = sep;
            let expected = [" 值2🧪 ", " 值1🧪 ", &format!(" 值{n}🧪 ")].join(value);
            assert_eq!(read(&o, h).unwrap(), expected);
        }
        assert_eq!(h.len(), n);
    }
}

#[test]
fn comparison_reads_complete_records_without_using_the_merge_separator() {
    let half = LIMIT / 2;
    let a = format!("{}\r\n", "x".repeat(half - 2));
    let b = format!("{}\n", "x".repeat(half - 1));
    let records = Samples::new(
        [Content::Text(a.clone()), Content::Text(b.clone())].into_iter(),
        true,
    );
    for h in [&records.reference, &records.saved] {
        let o = order(h, &[2, 1]);
        assert!(o.request(h, &policy()).is_err());
        let pair = o
            .pair(h, &policy())
            .unwrap()
            .read_pair(&AtomicBool::new(false))
            .unwrap();
        assert_eq!(pair, [b.clone(), a.clone()]);
        assert!(
            o.pair(h, &policy())
                .unwrap()
                .read_pair(&AtomicBool::new(true))
                .is_err()
        );
        let mut blocked = policy();
        blocked.excluded.push("synthetic.exe".into());
        assert!(o.pair(h, &blocked).is_err());
    }
}

#[test]
fn comparison_drops_on_invalid_source_and_keeps_an_unrelated_record_update() {
    let mut records = Samples::new(
        ["one", "two", "three"]
            .into_iter()
            .map(|s| Content::Text(s.into())),
        true,
    );
    let h = &mut records.saved;
    let mut mode = Mode {
        category: Category::Text,
        pinned_only: false,
        scope: Default::default(),
        selected: None,
        policy: policy(),
        order: order(h, &[2, 1]),
        work: None,
        proof: None,
        comparison: Some(
            diff::Comparison::new(["two".into(), "one".into()], &AtomicBool::new(false)).unwrap(),
        ),
        error: None,
    };
    h.recorded(3, None, false);
    mode.check_comparison(h);
    assert!(mode.reviewing() && mode.proof.is_none());
    h.recorded(2, None, false);
    mode.check_comparison(h);
    assert!(!mode.reviewing());
    assert_eq!(mode.error, Some(STALE));
}

#[test]
fn count_type_and_source_rules_are_all_or_nothing() {
    let values = (1..=21).map(|i| Content::Text(format!("x{i}"))).chain([
        Content::Text("https://example.invalid/".into()),
        Content::Files(vec!["sample.txt".into()]),
        Content::Image(formats::Bitmap::from_session_pixels(1, 1, vec![1, 2, 3, 0]).unwrap()),
    ]);
    let mut rows = Samples::new(values, false);
    let h = &mut rows.saved;
    let mut o = Order::default();
    assert!(o.request(h, &policy()).is_err());
    o.toggle(h.get(1).unwrap(), &policy()).unwrap();
    assert!(o.request(h, &policy()).is_err());
    for id in 22..=24 {
        assert!(o.toggle(h.get(id).unwrap(), &policy()).is_err());
    }
    for id in 2..=20 {
        o.toggle(h.get(id).unwrap(), &policy()).unwrap();
    }
    assert!(o.toggle(h.get(21).unwrap(), &policy()).is_err());
    assert!(read(&o, h).is_ok());
    let mut blocked = policy();
    blocked.excluded.push("synthetic.exe".into());
    assert!(o.request(h, &blocked).is_err());
    h.recorded(12, None, false);
    assert!(o.request(h, &policy()).is_err());
    let none = order(h, &[12, 15]);
    blocked.excluded = vec!["other.exe".into()];
    assert!(none.request(h, &blocked).is_err());
    assert!(read(&none, h).is_ok());
    h.remove(12);
    assert!(none.request(h, &policy()).is_err());
}

#[test]
fn payload_limit_includes_separator_and_is_independent_of_ordinary_copy_limit() {
    for extra in [false, true] {
        let values = (1..=8)
            .map(|i| Content::Text("m".repeat(32767 + usize::from(i == 8 || (i == 1 && extra)))));
        let rows = Samples::new(values, false);
        let o = order(&rows.reference, &[1, 2, 3, 4, 5, 6, 7, 8]);
        let o = Order {
            sep: Separator::Comma,
            ..o
        };
        match read(&o, &rows.reference) {
            Ok(value) => {
                assert!(!extra);
                assert_eq!(value.len(), LIMIT);
                assert!(native::prepare_merged(&value).is_ok());
                assert!(native::prepare(&Content::Text(value)).is_err());
            }
            Err(_) => assert!(extra),
        }
    }
    assert!(native::prepare_merged("before\0after").is_err());
    assert!(native::prepare_merged(&"a".repeat(LIMIT + 1)).is_err());
}

#[test]
fn preview_has_no_hidden_tail_or_split_grapheme() {
    let text = "a\r\n你🧑🏽‍💻e\u{301}".repeat(6000);
    let doc = Document::new(text.clone());
    assert!(doc.pages.len() > 20);
    let mut ranges = doc.pages.iter().peekable();
    for (i, _) in text.grapheme_indices(true) {
        if ranges.peek().is_some_and(|r| r.start == i) {
            ranges.next();
        }
    }
    assert!(ranges.next().is_none());
    let shown: String = doc.pages.iter().map(|r| &doc.text[r.clone()]).collect();
    assert_eq!(shown, text);
    let long = Document::new("x".repeat(LIMIT));
    assert_eq!(long.pages.len(), 64);
    assert_eq!(long.pages.last().unwrap().end, LIMIT);
}

#[test]
fn lost_part_changed_text_and_cancellation_never_prepare_partial_payload() {
    let rows = Samples::new(["first", "second"].map(|v| Content::Text(v.into())), true);
    let o = order(&rows.saved, &[2, 1]);
    let doc = Document::new(read(&o, &rows.saved).unwrap());
    let bad = Document::new("other\r\nfirst".into());
    let alive = AtomicBool::new(false);
    let batch = || o.request(&rows.saved, &policy()).unwrap();
    assert!(bad.checked(batch(), &alive).is_err());
    assert!(doc.checked(batch(), &alive).is_ok());
    let work = Work(Arc::new(AtomicBool::new(false)));
    let cancelled = work.0.clone();
    drop(work);
    assert!(doc.checked(batch(), &cancelled).is_err());
    rows.corrupt(1);
    assert!(doc.checked(batch(), &alive).is_err());
    assert!(read(&o, &rows.saved).is_err());
    assert!(
        o.pair(&rows.saved, &policy())
            .unwrap()
            .read_pair(&alive)
            .is_err()
    );
}
