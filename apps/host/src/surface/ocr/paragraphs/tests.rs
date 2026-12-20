use super::*;

fn line(x: i32, y: i32, w: i32, h: i32, text: &str) -> (Area, Vec<u16>) {
    (Area { x, y, w, h }, text.encode_utf16().collect())
}

#[test]
fn indents_overlap_and_hanging_links_preserve_page_order() {
    // An indented header and overlapping line boxes once became false columns.
    let input = vec![
        line(60, 0, 132, 32, "Garden notes"),
        line(15, 60, 340, 20, "The morning walk through"),
        line(12, 73, 350, 20, "the garden was quiet."),
        line(11, 130, 140, 20, "More in"),
        line(158, 130, 162, 20, "the guide."),
        line(32, 180, 9, 20, "•"),
        line(52, 180, 260, 20, "First set of field"),
        line(51, 205, 240, 20, "notes"),
        line(32, 235, 260, 20, "•Second set of notes"),
        line(31, 260, 270, 20, "• Third set of notes"),
        line(12, 310, 210, 20, "Figure 1: Gardens"),
    ];
    let (plan, t) = Plan::new(input, 0);
    assert_eq!(
        plan.segments,
        [
            "Garden notes",
            "The morning walk through the garden was quiet.",
            "More in the guide.",
            "• First set of field notes",
            "•Second set of notes",
            "• Third set of notes",
            "Figure 1: Gardens",
        ]
    );
    assert_eq!(
        t.paragraphs.iter().map(Paragraph::role).collect::<Vec<_>>(),
        ["heading", "body", "body", "list", "list", "list", "caption"]
    );
    assert_eq!(
        t.paragraphs
            .iter()
            .flat_map(|p| p.lines.clone())
            .collect::<Vec<_>>(),
        (0..11).collect::<Vec<_>>()
    );
}

#[test]
fn existing_multi_column_vertical_and_unpositioned_order_survives() {
    let (_, t) = Plan::new(
        vec![
            line(0, 0, 540, 40, "News"),
            line(10, 100, 210, 20, "The left column"),
            line(11, 125, 210, 20, "continues here."),
            line(290, 100, 200, 20, "Next column"),
            line(460, 180, 20, 140, "右侧竖排"),
            line(430, 180, 20, 140, "左侧竖排"),
            line(0, 0, 0, 0, "Unpositioned text"),
        ],
        0,
    );
    assert_eq!(
        t.paragraphs
            .iter()
            .flat_map(|p| p.lines.clone())
            .collect::<Vec<_>>(),
        (0..7).collect::<Vec<_>>()
    );
    assert_eq!(t.paragraphs[1].lines, [1, 2]);
    assert_eq!(t.paragraphs[2].source, "Next column");
    assert!(t.original.ends_with("Unpositioned text"));
}

#[test]
fn segments_prefer_whole_sentences_and_enforce_the_utf16_budget() {
    let a = format!("{}.", "Alpha ".repeat(75).trim_end());
    let b = format!("{}.", "Bravo ".repeat(55).trim_end());
    let mut pieces = Vec::new();
    let sentences = segment(&format!("{a} {b}"), &mut pieces);
    assert_eq!(&pieces[sentences], &[a, b]);
    let words = "flower ".repeat(120);
    let split = segment(&words, &mut pieces);
    assert!(split.len() > 1);
    assert_eq!(pieces[split].join(" "), words.trim_end());
    for grapheme in ["😀", "e\u{301}", "𠮷\u{301}"] {
        let input = grapheme.repeat(650);
        let split = segment(&input, &mut pieces);
        assert!(split.len() > 1);
        assert_eq!(pieces[split.clone()].concat(), input);
        assert!(pieces[split].iter().all(|s| s.ends_with(grapheme)));
    }
    assert!(
        pieces
            .iter()
            .all(|s| (1..=640).contains(&s.encode_utf16().count()))
    );

    // Never send an incomplete paragraph if a single grapheme cannot fit.
    let before = pieces.len();
    let input = format!("First sentence. A{}", "\u{301}".repeat(640));
    assert!(segment(&input, &mut pieces).is_empty());
    assert_eq!(pieces.len(), before);
}

#[test]
fn one_missing_piece_keeps_a_placeholder_and_preserves_all_later_ids() {
    let long = "Quiet morning in the park. ".repeat(90);
    let (plan, mut t) = Plan::new(
        vec![
            line(0, 0, 200, 20, &long),
            line(0, 90, 200, 20, "Second row"),
        ],
        0,
    );
    assert!(plan.ranges[0].len() > 1);
    assert_eq!(plan.ranges[1].start, plan.ranges[0].end);
    let mut pieces = vec!["开头".to_owned(); plan.ranges[0].len()];
    pieces[1].clear();
    assert_eq!(joined(&pieces), None);
    t.apply(vec![(1, "第二行".into())]);
    assert_eq!(t.failed, 1);
    assert_eq!(t.text, format!("[{}]\r\n\r\n第二行", tr("待翻译")));
    assert!(t.original.contains("Quiet morning"));
}

#[test]
fn skipped_paragraphs_use_source_ignore_late_results_and_restore_edits() {
    let input = ["A", "B", "C", "D"]
        .into_iter()
        .enumerate()
        .map(|(i, s)| line(0, i as i32 * 60, 200, 20, s))
        .collect();
    let (_, mut t) = Plan::new(input, 0);
    assert!(t.revise(0, "校订", true));
    assert!(t.revise(0, "机译", false));
    assert!(t.revise(2, "人工", true));
    let revision = t.revision;
    t.set_skipped(&[0, 1, 2], true);
    assert_eq!(t.revision, revision + 1);
    assert_eq!(t.failed, 1);
    assert!(!t.paragraphs[1].missing());
    assert!(t.paragraphs[3].missing());
    assert!(!t.revise(0, "过期重译", false));
    t.apply(vec![(1, "过期结果".into()), (3, "第四段".into())]);
    assert_eq!(t.text, "A\r\n\r\nB\r\n\r\nC\r\n\r\n第四段");
    assert_eq!(t.failed, 0);
    t.set_skipped(&[0, 1, 2], false);
    assert_eq!(t.failed, 1);
    assert!(t.paragraphs[1].missing());
    assert_eq!(t.paragraphs[0].manual.as_deref(), Some("校订"));
    assert!(!t.paragraphs[0].edited);
    assert!(t.paragraphs[2].edited);
    assert_eq!(
        t.text,
        format!("机译\r\n\r\n[{}]\r\n\r\n人工\r\n\r\n第四段", tr("待翻译"))
    );
}

#[test]
fn skipped_state_follows_the_ocr_id_when_a_rescan_inserts_an_earlier_row() {
    let mut input = vec![line(0, 120, 240, 20, "Bottom")];
    let (_, mut t) = Plan::new(input.clone(), 0);
    assert!(t.revise(0, "人工校对", true));
    t.active = Some(0);
    t.set_skipped(&[0], true);
    input.push(line(0, 0, 240, 20, "Top"));
    supplement(&input, 1, 1, Some(&mut t)).unwrap();
    assert_eq!(t.active, Some(1));
    assert_eq!(t.failed, 1);
    assert!(t.paragraphs[0].missing());
    assert_eq!(t.paragraphs[1].lines, [0]);
    assert!(t.paragraphs[1].skipped);
    assert!(t.text.ends_with("Bottom"));
    t.set_skipped(&[1], false);
    assert!(t.text.ends_with("人工校对"));
}

fn result(lines: Vec<(Area, Vec<u16>)>) -> ResultText {
    let text = lines
        .iter()
        .map(|(_, s)| String::from_utf16_lossy(s))
        .collect::<Vec<_>>()
        .join("\r\n");
    ResultText { text, lines }
}

#[test]
fn supplemental_crop_inserts_pending_paragraph_without_losing_active_edit() {
    let input = vec![line(0, 0, 240, 20, "Top"), line(0, 120, 240, 20, "Bottom")];
    let (_, mut t) = Plan::new(input.clone(), 0);
    assert!(t.revise(1, "人工校对", true));
    t.active = Some(1);
    let mut view = View {
        result: Some(result(input)),
        translated: Some(t),
        ..Default::default()
    };
    let more = || Ok(result(vec![line(0, 0, 240, 20, "Middle")]));
    let rect = Area {
        x: 0,
        y: 60,
        w: 240,
        h: 20,
    };
    scan::merge(&mut view, rect, more()).unwrap();
    let t = view.translated.as_ref().unwrap();
    assert_eq!(t.original, "Top\r\n\r\nMiddle\r\n\r\nBottom");
    assert_eq!(t.active, Some(2));
    assert_eq!(t.paragraphs[1].lines, [2]);
    assert!(t.paragraphs[1].translated.is_empty());
    assert_eq!(t.paragraphs[2].lines, [1]);
    assert_eq!(t.paragraphs[2].manual.as_deref(), Some("人工校对"));
    assert!(t.text.ends_with("人工校对"));
    assert_eq!(t.failed, 2);
    assert!(scan::merge(&mut view, rect, more()).is_err());
    assert_eq!(view.supplements, 1);
    let base = view.result.as_ref().unwrap();
    assert_eq!(base.text, "Top\r\nMiddle\r\nBottom");
    let (plan, _) = Plan::new(base.lines.clone(), view.supplements);
    assert_eq!(plan.segments, ["Top", "Middle", "Bottom"]);
}

#[test]
fn rescan_during_retry_cannot_move_a_pending_index() {
    let input = vec![line(0, 0, 100, 20, "A")];
    let (_, mut t) = Plan::new(input.clone(), 0);
    t.paragraphs[0].busy = true;
    let mut view = View {
        result: Some(result(input)),
        translated: Some(t),
        ..Default::default()
    };
    assert!(
        scan::merge(
            &mut view,
            Area::default(),
            Ok(result(vec![line(0, 60, 100, 20, "B")]))
        )
        .is_err()
    );
    assert_eq!(view.result.as_ref().unwrap().lines.len(), 1);
    assert_eq!(view.translated.as_ref().unwrap().paragraphs.len(), 1);
}

#[test]
fn rejected_supplement_keeps_all_source_ids_and_manual_edit_reservations() {
    let input = (0..5)
        .map(|i| line(0, i * 60, 240, 20, "Original"))
        .collect::<Vec<_>>();
    let (_, mut t) = Plan::new(input.clone(), 0);
    for i in 0..4 {
        assert!(t.revise(i, &"甲".repeat(24_000), true));
        assert!(t.revise(i, "精简", false));
    }
    t.set_skipped(&[0, 1, 2, 3], true);
    assert!(!t.revise(4, &"乙".repeat(2300), true));
    assert!(t.revise(4, &"乙".repeat(2280), true));
    let mut view = View {
        result: Some(result(input)),
        translated: Some(t),
        ..Default::default()
    };
    let extra = result(vec![line(0, 350, 180, 20, "One more")]);
    assert!(scan::merge(&mut view, Area::default(), Ok(extra)).is_err());
    let too_long = result(vec![
        line(0, 350, 180, 20, "First"),
        line(0, 400, 180, 20, &"a".repeat(1001)),
    ]);
    assert!(scan::merge(&mut view, Area::default(), Ok(too_long)).is_err());
    assert_eq!(view.supplements, 0);
    assert_eq!(view.result.as_ref().unwrap().lines.len(), 5);
    let t = view.translated.unwrap();
    assert_eq!(t.paragraphs.len(), 5);
    assert_eq!(
        t.paragraphs[3].manual.as_deref().unwrap().chars().count(),
        24_000
    );
}

#[test]
fn automatic_send_limits_leave_all_remaining_source_available() {
    let input = (0..MAX_BLOCKS + 1)
        .map(|i| line(0, 60 * i as i32, 120, 20, "Sample"))
        .collect();
    let (plan, t) = Plan::new(input, 0);
    assert_eq!(plan.segments.len(), MAX_PARAGRAPHS);
    assert_eq!(t.paragraphs.len(), MAX_BLOCKS + 1);
    assert_eq!(t.failed, MAX_BLOCKS + 1);
    assert_eq!(t.text.split("\r\n\r\n").count(), MAX_BLOCKS + 1);
}
