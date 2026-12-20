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
