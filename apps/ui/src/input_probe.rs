//! In-process events only. No system-wide keyboard, pointer or clipboard access.
use super::*;
use gpui::{EntityInputHandler, Keystroke};
use gpui::{
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point,
};

fn pointer(w: &mut Window, cx: &mut App, position: Point<Pixels>, phase: usize, shift: bool) {
    let modifiers = gpui::Modifiers {
        shift,
        ..Default::default()
    };
    let event = match phase {
        0 => PlatformInput::MouseDown(MouseDownEvent {
            position,
            button: MouseButton::Left,
            modifiers,
            click_count: 1,
            ..Default::default()
        }),
        1 => PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: Some(MouseButton::Left),
            modifiers,
        }),
        _ => PlatformInput::MouseUp(MouseUpEvent {
            position,
            button: MouseButton::Left,
            modifiers,
            click_count: 1,
        }),
    };
    w.dispatch_event(event, cx);
}

pub(super) fn selection(view: Entity<Workspace>, w: &mut Window, cx: &mut App, n: usize) {
    let v = view.read(cx);
    let frame = &v.body.frame;
    let count = frame.count();
    let Some(bounds) = frame.viewport() else {
        println!("failed,no viewport");
        cx.quit();
        return;
    };
    let above = gpui::point(bounds.center().x, bounds.top() - px(65.));
    let below = gpui::point(bounds.center().x, bounds.bottom() + px(65.));
    let first = frame.point(0, "在副屏框选一段文字，".len());
    let emoji = frame.point(1, "固定选区后切换鼠标穿透，检查底图位置。\n".len());
    let last = frame.point(1, "固定选区后切换鼠标穿透，检查底图位置。\n🖼️".len());
    let tail_start = frame.point(COUNT - 2, TOPICS[2].1.find("原先").unwrap());
    let tail_end = frame.point(COUNT - 1, "核对声音".len());
    let expected = "添加箭头和中文批注。\r\n\r\n固定选区后切换鼠标穿透，检查底图位置。\r\n🖼️";
    let valid = match n {
        3 | 6 => v.messages.is_focused(w) && v.copied_messages().as_deref() == Some(expected),
        9 => v.copied_messages().as_deref() == Some("🖼️"),
        11 => v.selection == Some((0, 0)) && !v.body.active(),
        13 => v.selection == Some((0, 1)) && v.copied_messages() == selected_text(&v.rows, (0, 1)),
        14 => v.selection == Some((0, 0)),
        16..=18 => tail_start.is_some() && tail_end.is_some() && first.is_none(),
        19 => v.copied_messages().as_deref() == Some("原先的输入框。\r\n\r\n核对声音"),
        30 => v.scrolling() && v.body_rows() >= 5,
        33 => !v.scrolling() && !v.body.dragging() && v.body_rows() >= 5,
        39 => v.scrolling() && v.body.dragging(),
        42 => !v.scrolling() && v.body.dragging(),
        45 => v.scrolling(),
        47 => !v.scrolling() && !v.body.dragging() && v.input.focus_handle(cx).is_focused(w),
        51 => tail_end.is_some(),
        57 => !v.scrolling() && v.body.dragging(),
        59 => !v.scrolling() && !v.body.dragging(),
        _ => true,
    };
    if !valid
        || !(1..=32).contains(&count)
        || (n < 15 && (first.is_none() || emoji.is_none() || last.is_none()))
    {
        println!(
            "failed,step={n},painted={count},rows={:?},body_rows={},dragging={},scrolling={},top={:?}",
            v.selection,
            v.body_rows(),
            v.body.dragging(),
            v.scrolling(),
            v.list.logical_scroll_top()
        );
        cx.quit();
        return;
    }
    if n == 3 && std::env::args_os().any(|arg| arg == "--hold-selection") {
        let delay = cx
            .background_executor()
            .timer(std::time::Duration::from_secs(6));
        cx.spawn(async move |cx| {
            delay.await;
            cx.update(|cx| cx.quit());
        })
        .detach();
        return;
    }
    if matches!(n, 19 | 30 | 33 | 39 | 42 | 45 | 47 | 57 | 59) {
        println!(
            "step={n},top={},selected={},dragging={},scrolling={}",
            v.list.logical_scroll_top().item_ix,
            v.body_rows(),
            v.body.dragging(),
            v.scrolling()
        );
    }
    match n {
        0..=2 => pointer(w, cx, if n == 0 { first } else { last }.unwrap(), n, false),
        3..=5 => pointer(
            w,
            cx,
            if n == 3 { last } else { first }.unwrap(),
            n - 3,
            false,
        ),
        6..=8 => pointer(
            w,
            cx,
            if n == 6 { emoji } else { last }.unwrap(),
            n - 6,
            false,
        ),
        9 | 10 => pointer(w, cx, first.unwrap(), if n == 9 { 0 } else { 2 }, false),
        11 | 12 => pointer(w, cx, last.unwrap(), if n == 11 { 0 } else { 2 }, true),
        13 => {
            w.dispatch_keystroke(Keystroke::parse("shift-up").unwrap(), cx);
        }
        14 => view.update(cx, |this, cx| {
            this.list.scroll_to_end();
            cx.notify();
        }),
        15 => {}
        16..=18 => pointer(
            w,
            cx,
            if n == 16 { tail_start } else { tail_end }.unwrap(),
            n - 16,
            false,
        ),
        19 | 51 => pointer(w, cx, tail_end.unwrap(), 0, false),
        20 | 43 => pointer(w, cx, above, 1, false),
        30 | 48 => pointer(w, cx, above, 2, false),
        34 => pointer(w, cx, frame.center().unwrap(), 0, false),
        35 | 52 => pointer(w, cx, below, 1, false),
        40 => pointer(w, cx, frame.center().unwrap(), 1, false),
        45 => w.focus(&v.input.focus_handle(cx), cx),
        49 => view.update(cx, |this, cx| {
            this.list.scroll_to_end();
            cx.notify();
        }),
        57 => pointer(w, cx, below, 2, false),
        59 => {
            println!("passed,checks=60,rows={COUNT},last_frame_bodies={count}");
            cx.quit();
            return;
        }
        _ => {}
    }
    w.refresh();
    w.on_next_frame(move |w, cx| selection(view, w, cx, n + 1));
}

pub(super) fn step(view: Entity<Workspace>, w: &mut Window, cx: &mut App, n: usize) {
    let v = view.read(cx);
    let edit = v.draft.as_ref().unwrap_or(&v.input).clone();
    let focused = edit.focus_handle(cx).is_focused(w);
    let check = match n {
        0 => focused && v.rows.len() == COUNT,
        1 | 2 => focused && v.composing(cx) && v.query.is_empty() && v.rows.len() == COUNT,
        3 => focused && !v.composing(cx) && v.query == "中文" && v.rows.len() == 2500,
        4 => v.density.is_focused(w),
        5 => v.compact,
        6 | 11 | 14 => {
            v.settings.is_focused(w)
                && v.draft.is_none()
                && v.font_size == if n == 14 { 18 } else { 14 }
        }
        7 | 12 => focused && v.draft.is_some() && edit.read(cx).query() == "14",
        8 => focused && edit.read(cx).query() == "23",
        9 => focused && v.invalid && v.font_size == 14,
        10 => v.apply.is_focused(w),
        13 => edit.read(cx).query() == "18",
        15 => v.messages.is_focused(w),
        16 => v.selection == Some((0, 0)),
        17 => {
            v.selection == Some((0, 1))
                && selected_text(&v.rows, (0, 1)).is_some_and(|s| s.contains("\r\n\r\n"))
        }
        18 => v.selection == Some((0, 0)),
        19 => v.settings.is_focused(w),
        20 => v.draft.is_some() && focused,
        21 => v.apply.is_focused(w),
        22 => v.cancel.is_focused(w),
        23 => v.draft.is_none() && v.settings.is_focused(w) && v.font_size == 18,
        _ => false,
    };
    if !check {
        println!(
            "failed,step={n},rows={},focused={focused},invalid={},size={},selection={:?}",
            v.rows.len(),
            v.invalid,
            v.font_size,
            v.selection
        );
        cx.quit();
        return;
    }
    match n {
        0 => edit.update(cx, |f, cx| {
            f.replace_and_mark_text_in_range(None, "zhong", Some(5..5), w, cx)
        }),
        2 | 7 | 12 => edit.update(cx, |f, cx| {
            let text = match n {
                2 => "中文",
                7 => "23",
                _ => "18",
            };
            f.replace_text_in_range(None, text, w, cx)
        }),
        23 => {
            println!("passed,checks=24,rows=2500,font=18");
            cx.quit();
            return;
        }
        _ => {
            let key = match n {
                1 | 3 | 5 | 9 | 14 | 20 | 21 => "tab",
                4 => "space",
                6 | 8 | 11 | 13 | 19 | 22 => "enter",
                10 => "escape",
                15 => "down",
                16 => "shift-down",
                17 => "shift-up",
                18 => "shift-tab",
                _ => unreachable!(),
            };
            w.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx);
        }
    }
    w.refresh();
    w.on_next_frame(move |w, cx| step(view, w, cx, n + 1));
}
