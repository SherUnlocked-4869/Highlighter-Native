use super::*;

fn area(w: f32, h: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(14.), px(52.)), size(px(w), px(h)))
}

fn sample(id: usize, bounds: [i32; 4]) -> Row {
    Row {
        id,
        bounds,
        kind: "body".into(),
        source: String::new(),
        translation: String::new(),
        busy: false,
        edited: false,
        restorable: false,
        audit: None,
        skipped: false,
    }
}

#[test]
fn one_to_one_and_width_follow_monitor_dpi() {
    for scale in [1., 1.25, 1.5, 1.75, 2.] {
        let mut p = Viewport::new([900, 6800], None);
        p.resize(area(480., 600.), scale);
        assert_eq!(p.zoom, 0);
        assert_eq!(p.rect([0., 0., 900., 6800.]).size.width, px(480.));
        p.magnify(Zoom::Set(100), None);
        let b = p.rect([0., 0., 400., 400.]);
        assert_eq!(p.scale(), 1.);
        assert_eq!((f32::from(b.size.width) * scale).round(), 400.);
        p.magnify(Zoom::Set(-1), None);
        assert_eq!(p.origin, [0., 0.]);
        let whole = p.rect([0., 0., 900., 6800.]);
        assert!(whole.size.width <= px(480.) && whole.size.height <= px(600.));
    }
}

#[test]
fn pan_limits_cursor_zoom_resize_and_edge_alignment() {
    let mut p = Viewport::new([2600, 7500], None);
    p.zoom = 100;
    p.resize(area(800., 640.), 1.);
    p.pan([550., 3000.]);
    let mouse = [200., 220.];
    let at = p.source(mouse);
    p.magnify(Zoom::Step(1), Some(mouse));
    for i in 0..2 {
        assert!((p.source(mouse)[i] - at[i]).abs() < 0.01);
    }
    let center = p.source([400., 320.]);
    p.resize(area(600., 540.), 1.5);
    for i in 0..2 {
        assert!((p.source([450., 405.])[i] - center[i]).abs() < 0.01);
    }
    let a = p.rect([0., 0., 512., 512.]);
    let b = p.rect([512., 0., 512., 512.]);
    assert!((f32::from(a.right() - b.left())).abs() < 0.01);
    p.pan([-10., 999999.]);
    assert_eq!(p.origin, [0., p.limit()[1]]);
    let bar = p.bar(1).unwrap();
    assert_eq!(bar.position, bar.travel);
}

#[test]
fn reveal_before_first_paint_and_bidirectional_paragraph_hits() {
    let mut p = Viewport::new([640, 6400], None);
    let items = [
        sample(80, [25, 40, 500, 40]),
        sample(27, [24, 3400, 570, 75]),
        sample(905, [40, 3420, 52, 20]),
        sample(19, [25, 6260, 480, 88]),
    ];
    p.reveal(items[1].bounds);
    p.resize(area(400., 360.), 1.5);
    assert_eq!(p.nearest(&items), Some(27));
    let point = p.rect([50., 3425., 20., 10.]).center();
    assert_eq!(p.clicked(&items, p.local(point)), Some(905));
    p.pan([0., 0.]);
    assert_eq!(p.nearest(&items), Some(80));
    p.pan(p.limit());
    assert_eq!(p.nearest(&items), Some(19));
    let old = p.origin;
    p.reveal([0; 4]);
    assert_eq!(p.origin, old);
}

#[test]
fn overview_round_trip_restores_location_and_respects_new_selection() {
    let mut p = Viewport::new([900, 26000], None);
    p.resize(area(600., 540.), 1.5);
    p.pan([0., 8412.]);
    p.magnify(Zoom::Set(-1), None);
    p.magnify(Zoom::Set(100), None);
    assert_eq!(p.origin, [0., 8412.]);
    p.magnify(Zoom::Set(-1), None);
    p.reveal([0, 22000, 900, 200]);
    p.magnify(Zoom::Set(0), None);
    assert_eq!(p.source([450., 405.]), [450., 22100.]);
}

#[test]
fn hidden_picture_uses_the_latest_pin_origin_without_replaying_pending_reveal() {
    let mut p = Viewport::new([1000, 22000], None);
    p.reveal([100, 16000, 480, 30]);
    p = Viewport::restored(p.dim, 100, [330., 1480.]);
    p.resize(area(500., 700.), 1.25);
    assert_eq!(p.zoom, 100);
    assert_eq!(p.origin, [330., 1480.]);
    p = Viewport::restored(p.dim, 0, [950., 21780.]);
    p.resize(area(500., 700.), 1.25);
    assert_eq!(p.origin, [0., 20600.]);
}

#[test]
fn previous_origin_survives_reopen_and_is_clamped_to_view() {
    let position = ReadingPosition {
        active: 7,
        first: 5,
        offset: 1.,
        font: 16,
        source: true,
        split: 0.44,
        zoom: 125,
        origin: [184.5, 2401.25],
    };
    let mut p = Viewport::new([1280, 14000], Some(position));
    p.resize(area(640., 600.), 1.25);
    assert_eq!(p.origin, position.origin);
    assert_eq!(p.zoom, 125);
    let mut q = Viewport::new(
        [32, 128],
        Some(ReadingPosition {
            zoom: 9999,
            origin: [f32::NAN, -35.],
            ..position
        }),
    );
    q.resize(area(420., 410.), 1.25);
    assert_eq!(q.zoom, 0);
    assert_eq!(q.origin, [0., 0.]);
}
