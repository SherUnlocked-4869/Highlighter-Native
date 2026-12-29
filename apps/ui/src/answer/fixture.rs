//! Exercise the result surface without opening native UI or connecting to a
//! session, a provider, the real clipboard or the transcript store.
use super::*;
use gpui::{TestAppContext, VisualTestContext};
use highlighter_host::settings::Appearance;
use platform_win::locale::{Language, with_test_language};

fn sample(w: &mut Window, cx: &mut Context<Answer>) -> Answer {
    let focus = cx.focus_handle();
    let buttons = surface::Buttons::new(cx);
    let input = input::field(cx, w, PLACEHOLDER, PLACEHOLDER, 3, String::new());
    input.update(cx, |edit, _| edit.composer());
    let kind = Kind::Answer;
    let link = Pipe::host(
        std::io::Cursor::new([b'O', b'K', 1, kind as u8]),
        std::io::sink(),
        kind,
    )
    .unwrap();
    let start = Start {
        id: "layout".into(),
        clipboard: None,
        source: "Sample 文本 1234 ".repeat(80),
        route: ai::Conversation::synthetic("very-long-tool-name-".repeat(30)),
        rect: [0; 4],
        turns: vec![
            Turn::completed(None, "sample\n".repeat(40)),
            Turn::completed(Some("问题".repeat(30)), "long-token".repeat(50)),
        ],
        link,
    };
    w.focus(&focus, cx);
    Answer::assemble(start, true, focus, buttons, input, w)
}

fn bounds(cx: &mut VisualTestContext, name: &'static str) -> Bounds<gpui::Pixels> {
    cx.debug_bounds(name)
        .unwrap_or_else(|| panic!("missing {name}"))
}

#[test]
fn sending_needs_a_committed_question_but_stop_stays_accessible() {
    let mut app = TestAppContext::single();
    app.update(|cx| {
        input::bind(cx);
        cx.set_reduce_motion(true);
    });
    let (view, cx) = app.add_window_view(sample);
    cx.simulate_resize(size(px(380.), px(340.)));
    for (value, composing, busy, enabled) in [
        ("", false, false, false),
        ("  ", false, false, false),
        ("问题", false, false, true),
        ("wen", true, false, false),
        ("", false, true, true),
    ] {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.input.update(cx, |f, cx| {
                    f.replace_all("", w, cx);
                    if composing {
                        f.replace_and_mark_text_in_range(None, value, None, w, cx);
                    } else {
                        f.replace_all(value, w, cx);
                    }
                });
                if busy {
                    v.requests.synthetic_busy();
                }
                cx.notify();
            })
        });
        cx.run_until_parked();
        cx.update(|w, cx| {
            assert_eq!(
                view.read(cx).buttons.send.is_rendered(w),
                enabled,
                "{value:?} {composing} {busy}"
            )
        });
        let editor = bounds(cx, "answer-editor");
        let button = bounds(cx, "send");
        assert!(editor.right() <= button.left() && button.right() <= px(380.));
    }
}

#[test]
fn selection_result_preserves_controls_and_reading_space_at_minimum_size() {
    for language in Language::ALL {
        with_test_language(language, || {
            let mut app = TestAppContext::single();
            app.update(|cx| {
                input::bind(cx);
                cx.set_reduce_motion(true);
            });
            let (view, cx) = app.add_window_view(sample);
            for (width, height) in [
                (380., 340.),
                (431., 380.),
                (432., 380.),
                (550., 560.),
                (990., 720.),
            ] {
                cx.simulate_resize(size(px(width), px(height)));
                for compact in [false, true] {
                    for phase in 0..4 {
                        cx.update(|w, cx| {
                            view.update(cx, |v, cx| {
                                Palette::preview(
                                    Appearance {
                                        compact,
                                        radius: if compact { 0 } else { 12 },
                                        accent: 0x155fb0,
                                        theme: if compact { 2 } else { 1 },
                                    },
                                    w,
                                );
                                v.pinned = compact;
                                v.clipboard = (phase == 3).then_some(1);
                                v.notice = match phase {
                                    1 => Some("追问最多 2000 字，请缩短后再引用".into()),
                                    3 => Some(tr("剪贴板内容已变化，请重新打开解释").to_owned()),
                                    _ => None,
                                };
                                v.turns[0].status = if phase == 2 {
                                    Status::Failed("A test error ".repeat(30))
                                } else {
                                    Status::Done
                                };
                                cx.notify();
                            })
                        });
                        cx.run_until_parked();
                        let title = bounds(cx, "panel-title");
                        let badge = bounds(cx, "panel-badge");
                        let pin = bounds(cx, "pin");
                        let close = bounds(cx, "close");
                        assert!(
                            title.right() <= badge.left()
                                && badge.right() <= pin.left()
                                && pin.right() <= close.left()
                                && close.right() <= px(width),
                            "{language:?} {width} {title:?} {badge:?} {pin:?} {close:?}"
                        );
                        let body = bounds(cx, "answer-conversation");
                        let status = bounds(cx, "answer-status");
                        assert!(
                            status.bottom() <= body.top() && body.size.height >= px(80.),
                            "{language:?} {width} {phase} {body:?} {status:?}"
                        );
                        let ids: &[&str] = if phase == 3 {
                            &["cancel-explanation", "confirm-explanation"]
                        } else {
                            let submit = bounds(cx, "send");
                            let edit = bounds(cx, "answer-editor");
                            assert!(
                                edit.right() <= submit.left()
                                    && submit.right() <= px(width)
                                    && body.bottom() <= edit.top()
                                    && edit.size.width >= px(120.),
                                "{language:?} {width} {edit:?} {submit:?} {body:?}"
                            );
                            &["quote", "retry", "copy"]
                        };
                        let mut right = px(0.);
                        for id in ids {
                            let button = bounds(cx, id);
                            assert!(
                                button.left() >= right
                                    && button.right() <= px(width)
                                    && button.size.width >= px(42.)
                                    && button.bottom() <= px(height)
                                    && button.top() >= body.bottom(),
                                "{language:?} {width} {phase} {id} {button:?}"
                            );
                            right = button.right();
                        }
                        cx.read(|cx| assert!(view.read(cx).scroll.max_offset().x <= px(1.)));
                    }
                }
            }
        });
    }
}
