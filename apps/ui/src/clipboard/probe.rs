//! One inactive secondary window, synthetic text and local GPUI events only.
use super::*;
use gpui::{EntityInputHandler, Keystroke};

pub(super) fn step(view: Entity<Panel>, w: &mut Window, cx: &mut App, n: usize) {
    let v = view.read(cx);
    let secondary = w
        .display(cx)
        .zip(cx.primary_display())
        .is_some_and(|(display, main)| display.id() != main.id());
    let item = v.selected.and_then(|id| v.history.get(id));
    let first = v.list.bounds_for_item(0);
    let valid = secondary
        && !v.reading
        && v.recording.is_none()
        && match n {
            0 => v.rows.is_empty() && v.search.focus_handle(cx).is_focused(w),
            1 => {
                v.rows.len() == 3
                    && first.is_some_and(|r| {
                        r.size.height > px(0.) && v.list.viewport_bounds().contains(&r.center())
                    })
            }
            2 => item.is_some_and(|i| i.preview.starts_with("演示")),
            3 => item.is_some_and(|i| i.pinned) && v.rows.first().copied() == v.selected,
            4 => v.preview,
            5 => !v.preview,
            6 => v.rows.len() == 1 && item.is_some_and(|i| i.pinned),
            7 => v.confirming && v.history.len() == 3,
            8 => !v.confirming && v.history.len() == 1 && item.is_some_and(|i| i.pinned),
            _ => false,
        };
    if !valid {
        eprintln!(
            "clipboard-probe failed at {n}, secondary={secondary}, rows={}, first={first:?}",
            v.rows.len()
        );
        cx.quit();
        return;
    }
    match n {
        0 => view.update(cx, |this, cx| {
            for text in [
                "示例一".to_owned(),
                "演示行 😀\r\n".repeat(24),
                "示例三".to_owned(),
            ] {
                this.history.add(text).unwrap();
            }
            this.refresh(None, cx);
        }),
        5 => v
            .search
            .clone()
            .update(cx, |f, cx| f.replace_text_in_range(None, "演示", w, cx)),
        8 => {
            println!("clipboard-probe passed secondary=1 checks=9 history=1 listener=0");
            cx.quit();
            return;
        }
        _ => {
            let key = match n {
                1 => "down",
                2 => "ctrl-d",
                3 => "ctrl-p",
                4 => "escape",
                6 | 7 => "ctrl-shift-delete",
                _ => unreachable!(),
            };
            w.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx);
        }
    }
    w.refresh();
    w.on_next_frame(move |w, cx| step(view, w, cx, n + 1));
}
