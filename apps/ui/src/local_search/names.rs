//! Temporary name review. Only the original basket can ever be delivered.
//! Every edit, including the hypothetical destination, dies with this view.
mod check;
mod view;

use super::*;
use check::{Destination, Draft};
use gpui::{Entity, Focusable, ScrollHandle};

pub(super) struct Review {
    draft: Draft,
    active: usize,
    trial: Entity<input::TextInput>,
    directory: Entity<input::TextInput>,
    destination: Destination,
    too_long: bool,
    copy_blocked: bool,
    scroll: ScrollHandle,
}

impl Review {
    fn composing(&self, cx: &App) -> bool {
        self.trial.read(cx).composing() || self.directory.read(cx).composing()
    }
}

impl Search {
    pub(super) fn open_names(&mut self, paths: &[String], w: &mut Window, cx: &mut Context<Self>) {
        if self.names.is_some() || self.preview.is_some() || self.reclaim_task.is_some() { return; }
        let Some(draft) = Draft::new(paths) else {
            self.error = Some(tr("文件列表无效或超出上限").into());
            cx.notify();
            return;
        };
        self.sort_picker.close();
        self.press = None;
        let trial = input::field(cx, w, "试填名称", "输入试填名称", 0, draft.0[0].trial.clone());
        let directory = input::field(cx, w, "假想目标目录", "可选，例如 D:\\附件", 0, String::new());
        for field in [&trial, &directory] {
            field.update(cx, |f, _| f.compact = true);
            cx.observe(field, |s, field, cx| {
                let Some(review) = s.names.as_mut() else { return };
                let value = field.read(cx);
                if value.composing() { return; }
                if field == review.trial {
                    if !review.too_long && value.query() == review.draft.0[review.active].trial { return; }
                    review.too_long = !review.draft.edit(review.active, value.query());
                } else if field == review.directory {
                    let destination = Destination::parse(value.query());
                    if destination == review.destination { return; }
                    review.destination = destination;
                } else { return; } // Late callback from a previously closed review.
                review.copy_blocked = false;
                cx.notify();
            }).detach();
        }
        self.names = Some(Review {
            draft, trial: trial.clone(), directory, destination: Destination::None,
            too_long: false, copy_blocked: false, active: 0, scroll: ScrollHandle::new(),
        });
        trial.update(cx, |f, cx| f.focus_and_select_all(w, cx));
        cx.notify();
    }

    fn close_names(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.names = None;
        w.focus(&self.input.focus_handle(cx), cx);
        cx.notify();
    }

    fn select_name(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.names.as_mut() else { return };
        if review.too_long || review.composing(cx) { return; }
        let Some(row) = review.draft.0.get(index) else { return };
        review.active = index;
        review.scroll.scroll_to_item(index);
        input::sync_text(&review.trial, &row.trial, w, cx);
        review.trial.update(cx, |f, cx| f.focus_and_select_all(w, cx));
        review.copy_blocked = false;
        cx.notify();
    }

    fn restore_name(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.names.as_mut() else { return };
        if review.composing(cx) { return; }
        let original = review.draft.0[review.active].original.clone();
        review.draft.edit(review.active, &original);
        review.too_long = false;
        review.copy_blocked = false;
        input::sync_text(&review.trial, &original, w, cx);
        review.trial.update(cx, |f, cx| f.focus_and_select_all(w, cx));
        cx.notify();
    }

    fn review_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.names.as_ref() else { return };
        if review.composing(cx) { return; }
        let m = e.keystroke.modifiers;
        if m.control || m.alt || m.platform { return; }
        match e.keystroke.key.as_str() {
            "escape" => self.close_names(w, cx),
            "tab" => if m.shift { w.focus_prev(cx); } else { w.focus_next(cx); },
            "up" | "down" if !m.shift => {
                let n = review.draft.0.len();
                let step = if e.keystroke.key == "up" { n - 1 } else { 1 };
                self.select_name((review.active + step) % n, w, cx);
            }
            _ => return,
        }
        w.prevent_default();
        cx.stop_propagation();
    }

    // Shared text fields normally handle Ctrl+C/Ctrl+X themselves. This
    // panel explicitly promises not to replace the user's clipboard.
    fn block_copy(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(review) = self.names.as_mut() {
            review.copy_blocked = true;
            w.prevent_default();
            cx.stop_propagation();
            cx.notify();
        }
    }
}
