//! In-process events only. No system-wide keyboard, pointer or clipboard access.
use super::*;
use gpui::{EntityInputHandler, Keystroke};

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
