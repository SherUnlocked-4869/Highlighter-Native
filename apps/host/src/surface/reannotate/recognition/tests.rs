use super::*;

fn sample() -> Canvas {
    let area = Area {
        w: 192,
        h: 120,
        ..Area::default()
    };
    let mut c = Canvas::allocate_dib(area, BitmapSource::Fill(255)).unwrap();
    c.screen.x = -1536;
    c.screen.y = -80;
    c.selection = area;
    c.editing = true;
    c.editor.delivery = drafts::Delivery::start(&c.editor);
    c
}

fn mark(c: &mut Canvas, tool: Tool) {
    c.editor.tool = tool;
    c.editor.begin((25, 24));
    assert!(c.editor.extend((92, 78), true));
}

fn detached(target: Option<Target>) -> Canvas {
    let mut c = sample();
    c.editor.reedit = Some(Session {
        target,
        document: None,
        is_copy: false,
        clean: c.editor.content_key(),
        saving: None,
        prompting: false,
        layout: reflow::State::new(c.selection),
        view: Area {
            x: 8,
            y: 12,
            w: 96,
            h: 60,
        },
        header: None,
        region: None,
    });
    c
}

#[test]
fn history_and_pin_edits_keep_their_revision_undo_and_hidden_target() {
    let hwnd = 31usize as HWND;
    for target in [
        None,
        Some(Target {
            hwnd: 32usize as HWND,
            id: 12,
        }),
    ] {
        let mut c = detached(target);
        let clean = Origin::for_editor(hwnd, &c).unwrap();
        assert!(!clean.keep && clean.capture.is_none());
        let base = Snapshot::recognition(&c).unwrap();
        mark(&mut c, Tool::Arrow);
        let edited = Snapshot::finished(&c).unwrap();
        assert_ne!(base.frame(), edited.frame());
        let origin = Origin::for_editor(hwnd, &c).unwrap();
        assert!(origin.keep && origin.capture.is_none());
        assert!(!clean.matches(&c));
        let pin = origin.result(&c).unwrap();
        assert_eq!(
            pin.screen,
            Area {
                x: -1528,
                y: -68,
                w: 96,
                h: 60
            }
        );
        assert_eq!(pin.selection, c.selection);
        assert_eq!(Snapshot::render(&pin).unwrap().frame(), base.frame());
        assert!(pin.editor.reedit.is_none() && pin.editor.document.is_none());
        assert!(Origin::for_editor(hwnd, &pin).is_none());
        assert!(origin.matches(&c));
        assert_eq!(Snapshot::finished(&c).unwrap().frame(), edited.frame());
        assert_eq!(
            c.editor
                .reedit
                .as_ref()
                .unwrap()
                .target
                .map(|t| (t.hwnd, t.id)),
            target.map(|t| (t.hwnd, t.id))
        );
        c.editor.revise(false, &mut c.caption);
        assert!(clean.matches(&c));
        c.editor.revise(true, &mut c.caption);
        assert!(origin.matches(&c));
    }
}

#[test]
fn region_and_board_detach_only_for_undelivered_edits_and_keep_privacy_masks() {
    let hwnd = 33usize as HWND;
    for board in [false, true] {
        let mut c = sample();
        c.editor.whiteboard = board;
        c.editor.skip_history = true;
        c.selection = Area {
            x: 9,
            y: 8,
            w: 156,
            h: 96,
        };
        assert!(Origin::for_editor(hwnd, &c).is_none());
        let blank = Snapshot::recognition(&c).unwrap();
        mark(&mut c, Tool::Mask);
        let masked = Snapshot::recognition(&c).unwrap();
        assert_ne!(masked.frame(), blank.frame());
        mark(&mut c, Tool::Arrow);
        let origin = Origin::for_editor(hwnd, &c).unwrap();
        assert!(origin.keep);
        assert_eq!(
            origin.capture,
            Some(if board {
                gallery::Source::Canvas
            } else {
                gallery::Source::Region
            })
        );
        let pin = origin.result(&c).unwrap();
        assert!(pin.editor.skip_history);
        assert_eq!(
            pin.screen,
            Area {
                x: -1527,
                y: -72,
                w: 156,
                h: 96
            }
        );
        assert_eq!(Snapshot::render(&pin).unwrap().frame(), masked.frame());
        let ticket = drafts::Output::submit(&mut c).unwrap();
        CANVASES.with_borrow_mut(|all| all.insert(hwnd, c));
        assert!(!drafts::read(None).unwrap().clean());
        assert!(ticket.complete(hwnd));
        assert!(drafts::read(None).unwrap().clean());
        let mut c = CANVASES.with_borrow_mut(|all| all.remove(&hwnd).unwrap());
        assert!(Origin::for_editor(hwnd, &c).is_none());
        c.editor.revise(false, &mut c.caption);
        assert!(Origin::for_editor(hwnd, &c).unwrap().keep);
    }
}

#[test]
fn failed_recognition_cannot_take_over_a_changed_editor_or_discard_another_pin() {
    let mut c = detached(None);
    mark(&mut c, Tool::Arrow);
    let origin = Origin::for_editor(34usize as HWND, &c).unwrap();
    let mut pin = origin.result(&c).unwrap();
    pin.editor.pin.id = 15;
    assert!(origin.temporary(&pin, 15));
    assert!(!origin.temporary(&pin, 16));
    pin.editor.pin.batch_hidden = true;
    assert!(!origin.temporary(&pin, 15));
    pin.editor.pin.batch_hidden = false;
    pin.screen.x += 1;
    assert!(!origin.temporary(&pin, 15));
    c.editor.composing = true;
    assert!(!origin.matches(&c));
    c.editor.composing = false;
    c.editor.reedit.as_mut().unwrap().layout.epoch += 1;
    assert!(!origin.matches(&c));
    let refreshed = Origin::for_editor(34usize as HWND, &c).unwrap();
    mark(&mut c, Tool::Box);
    assert!(!refreshed.matches(&c));
    c.selection.w = 8192;
    c.selection.h = 4097;
    let oversized = Origin::for_editor(34usize as HWND, &c).unwrap();
    assert!(oversized.result(&c).is_none());
    assert!(oversized.keep && oversized.matches(&c));
}
