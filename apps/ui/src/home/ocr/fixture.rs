//! TestPlatform and synthetic engine replies only, without probing OCR resources.
use super::*;
use gpui::{TestAppContext, VisualTestContext};
use platform_win::locale::{Language, with_test_language};
use std::cell::RefCell;

thread_local! {
    static SAVED: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
}

fn mock_save(value: Options) -> bool {
    SAVED.with_borrow_mut(|saved| saved.push(value.min_confidence));
    value.min_confidence != 0.44
}

fn window(app: &mut TestAppContext) -> (Entity<Home>, &mut VisualTestContext) {
    app.update(|cx| {
        input::bind(cx);
        cx.set_reduce_motion(true);
    });
    let (home, cx) = app.add_window_view(|w, cx| {
        w.activate_window();
        let mut home = crate::home::fixture::sample(w, cx);
        home.page = 3;
        home.tab = 1;
        home.capture_form.ocr.store = mock_save;
        home
    });
    cx.run_until_parked();
    (home, cx)
}

fn respond(home: &Entity<Home>, cx: &mut VisualTestContext, before: Option<Options>, value: f32) {
    cx.update(|w, cx| {
        home.update(cx, |h, cx| {
            h.capture_form.ocr.finish_check(
                before,
                Engine::Paddle(Options {
                    min_confidence: value,
                    ..Default::default()
                }),
                w,
                cx,
            );
            cx.notify();
        })
    });
    cx.run_until_parked();
}

fn type_value(field: &Entity<input::TextInput>, cx: &mut VisualTestContext, value: &str) {
    cx.update(|w, cx| {
        field.update(cx, |f, cx| {
            f.focus_and_select_all(w, cx);
            f.replace_all(value, w, cx);
        })
    });
    cx.run_until_parked();
}

#[test]
fn runtime_hints_coalesce_without_publishing_stale_status_or_touching_input() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static READS: AtomicUsize = AtomicUsize::new(0);
    fn read() -> usize {
        match READS.fetch_add(1, Ordering::SeqCst) {
            0 => OCR_FALLBACK,
            _ => OCR_WARM,
        }
    }

    let mut app = TestAppContext::single();
    let (home, cx) = window(&mut app);
    respond(&home, cx, None, 0.3);
    let field = cx.read(|cx| home.read(cx).capture_form.ocr.confidence.clone());
    type_value(&field, cx, "0.");
    SAVED.take();
    READS.store(0, Ordering::SeqCst);
    let seen = std::rc::Rc::new(RefCell::new(Vec::new()));
    let _observer = cx.update(|_, cx| {
        let seen = seen.clone();
        cx.observe(&home, move |h, cx| {
            seen.borrow_mut().push(h.read(cx).capture_form.ocr.runtime);
        })
    });
    cx.update(|_, cx| {
        home.update(cx, |h, cx| {
            let ocr = &mut h.capture_form.ocr;
            for _ in 0..64 {
                ocr.read_runtime(read, cx);
            }
            assert_eq!(READS.load(Ordering::SeqCst), 0);
            assert_eq!(ocr.runtime, None);
            assert!(ocr.runtime_read == RuntimeRead::Superseded);
        });
    });
    cx.run_until_parked();
    assert_eq!(READS.load(Ordering::SeqCst), 2);
    assert_eq!(seen.borrow().as_slice(), &[Some(OCR_WARM)]);
    cx.update(|_, cx| home.update(cx, |h, cx| h.capture_form.ocr.read_runtime(read, cx)));
    cx.run_until_parked();
    assert_eq!(READS.load(Ordering::SeqCst), 3);
    assert_eq!(seen.borrow().as_slice(), &[Some(OCR_WARM)]);
    cx.update(|w, cx| {
        let ocr = &home.read(cx).capture_form.ocr;
        assert!(ocr.runtime_read == RuntimeRead::Idle);
        assert_eq!(ocr.runtime, Some(OCR_WARM));
        assert_eq!(field.read(cx).query(), "0.");
        assert!(field.focus_handle(cx).is_focused(w));
    });
    cx.update(|_, cx| home.update(cx, |h, cx| h.capture_form.ocr.read_runtime(|| 0, cx)));
    cx.run_until_parked();
    assert_eq!(seen.borrow().as_slice(), &[Some(OCR_WARM), Some(0)]);
    assert!(SAVED.take().is_empty());
}

#[test]
fn failed_or_invalid_confidence_edits_survive_rechecks_and_escape_restores_saved_value() {
    let mut app = TestAppContext::single();
    let (home, cx) = window(&mut app);
    SAVED.take();
    respond(&home, cx, None, 0.3);
    let field = cx.read(|cx| home.read(cx).capture_form.ocr.confidence.clone());
    for invalid in ["", "1.25", "-0.05", "NaN", "inf", "34%"] {
        type_value(&field, cx, invalid);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        cx.update(|w, cx| assert!(field.focus_handle(cx).is_focused(w)));
        assert!(cx.debug_bounds("confidence-error").is_some());
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        respond(&home, cx, Some(Options::default()), 0.3);
        cx.read(|cx| assert_eq!(field.read(cx).query(), invalid));
        assert!(SAVED.take().is_empty());
    }
    type_value(&field, cx, "0.44");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.read(|cx| {
        let ocr = &home.read(cx).capture_form.ocr;
        assert_eq!(ocr.options().unwrap().min_confidence, 0.3);
        assert_eq!(ocr.confidence_error, Some(SAVE_FAILED));
        assert_eq!(field.read(cx).query(), "0.44");
    });
    cx.update(|w, cx| w.focus(&field.focus_handle(cx), cx));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(cx.debug_bounds("confidence-error").is_none());
    cx.read(|cx| assert_eq!(field.read(cx).query(), "0.30"));
    assert_eq!(SAVED.take(), [0.44]);
}

#[test]
fn pending_probe_respects_partial_input_and_later_completed_steps() {
    let mut app = TestAppContext::single();
    let (home, cx) = window(&mut app);
    SAVED.take();
    respond(&home, cx, None, 0.3);
    let field = cx.read(|cx| home.read(cx).capture_form.ocr.confidence.clone());
    type_value(&field, cx, "0.");
    respond(&home, cx, Some(Options::default()), 0.3);
    cx.read(|cx| assert_eq!(field.read(cx).query(), "0."));
    type_value(&field, cx, "0.95");
    cx.simulate_keystrokes("up up down enter");
    cx.run_until_parked();
    respond(&home, cx, Some(Options::default()), 0.3);
    cx.read(|cx| {
        let ocr = &home.read(cx).capture_form.ocr;
        assert_eq!(ocr.options().unwrap().min_confidence, 0.95);
        assert_eq!(field.read(cx).query(), "0.95");
    });
    assert_eq!(SAVED.take(), [1.0, 0.95]);
}

#[test]
fn after_action_stays_put_while_checking_and_changing_ocr_backends() {
    for language in Language::ALL {
        with_test_language(language, || {
            let mut app = TestAppContext::single();
            let (home, cx) = window(&mut app);
            for width in [680., 800., 960., 1440.] {
                cx.simulate_resize(size(px(width), px(450.)));
                let mut rects = Vec::new();
                for (engine, runtime) in [
                    (Engine::Unknown, None),
                    (Engine::Windows(None), None),
                    (Engine::Windows(Some(vec![])), None),
                    (
                        Engine::Windows(Some(vec!["Test language ".repeat(20)])),
                        None,
                    ),
                    (Engine::Paddle(Options::default()), None),
                    (Engine::Paddle(Options::default()), Some(0)),
                    (Engine::Paddle(Options::default()), Some(OCR_IDLE)),
                    (Engine::Paddle(Options::default()), Some(OCR_LOADING)),
                    (Engine::Paddle(Options::default()), Some(OCR_WARM)),
                    (Engine::Paddle(Options::default()), Some(OCR_FALLBACK)),
                ] {
                    cx.update(|_, cx| {
                        home.update(cx, |home, cx| {
                            home.capture_form.ocr.checking = matches!(engine, Engine::Unknown);
                            home.capture_form.ocr.engine = engine;
                            home.capture_form.ocr.runtime = runtime;
                            cx.notify();
                        })
                    });
                    cx.run_until_parked();
                    let rect = cx.debug_bounds("ocr-after-row").unwrap();
                    rects.push(rect);
                }
                assert!(
                    rects
                        .iter()
                        .all(|r| *r == rects[0] && r.bottom() <= px(450.)),
                    "{language:?} {width} {rects:?}"
                );
            }
        });
    }
}
