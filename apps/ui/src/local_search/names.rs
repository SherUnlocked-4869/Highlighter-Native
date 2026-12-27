//! Temporary name review. Only the original basket can ever be delivered.
//! Every edit, including the hypothetical destination, dies with this view.
mod check;
mod view;

use super::*;
use check::{Destination, Draft};
use gpui::{Entity, EntityInputHandler, Focusable, ScrollHandle};

pub(super) struct Review {
    draft: Draft,
    active: usize,
    trial: Entity<input::TextInput>,
    directory: Entity<input::TextInput>,
    destination: Destination,
    too_long: bool,
    clipboard_notice: Option<&'static str>,
    scroll: ScrollHandle,
}

impl Review {
    fn composing(&self, cx: &App) -> bool {
        self.trial.read(cx).composing() || self.directory.read(cx).composing()
    }
}

// The shared single-line editor folds CR/LF to spaces. For a name or path,
// accepting that different string would give a misleading validation result.
fn paste_single_line(text: &str, insert: impl FnOnce(&str)) -> bool {
    if text.contains(['\r', '\n', '\u{85}', '\u{2028}', '\u{2029}']) {
        return false;
    }
    insert(text);
    true
}

impl Search {
    pub(super) fn open_names(&mut self, paths: &[String], w: &mut Window, cx: &mut Context<Self>) {
        if self.names.is_some() || self.preview.is_some() || self.reclaim_task.is_some() {
            return;
        }
        let Some(draft) = Draft::new(paths) else {
            self.error = Some(tr("文件列表无效或超出上限").into());
            cx.notify();
            return;
        };
        self.sort_picker.close();
        self.press = None;
        let trial = input::field(
            cx,
            w,
            "试填名称",
            "输入试填名称",
            0,
            draft.0[0].trial.clone(),
        );
        let directory = input::field(
            cx,
            w,
            "假想目标目录",
            "可选，例如 D:\\附件",
            0,
            String::new(),
        );
        for field in [&trial, &directory] {
            field.update(cx, |f, _| f.compact = true);
            cx.observe(field, |s, field, cx| {
                let Some(review) = s.names.as_mut() else {
                    return;
                };
                let value = field.read(cx);
                if value.composing() {
                    return;
                }
                if field == review.trial {
                    if !review.too_long && value.query() == review.draft.0[review.active].trial {
                        return;
                    }
                    review.too_long = !review.draft.edit(review.active, value.query());
                } else if field == review.directory {
                    let destination = Destination::parse(value.query());
                    if destination == review.destination && review.clipboard_notice.is_none() {
                        return;
                    }
                    review.destination = destination;
                } else {
                    return;
                } // Late callback from a previously closed review.
                review.clipboard_notice = None;
                cx.notify();
            })
            .detach();
        }
        self.names = Some(Review {
            draft,
            trial: trial.clone(),
            directory,
            destination: Destination::None,
            too_long: false,
            clipboard_notice: None,
            active: 0,
            scroll: ScrollHandle::new(),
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
        let Some(review) = self.names.as_mut() else {
            return;
        };
        if review.too_long || review.composing(cx) {
            return;
        }
        let Some(row) = review.draft.0.get(index) else {
            return;
        };
        review.active = index;
        review.scroll.scroll_to_item(index);
        input::sync_text(&review.trial, &row.trial, w, cx);
        review
            .trial
            .update(cx, |f, cx| f.focus_and_select_all(w, cx));
        review.clipboard_notice = None;
        cx.notify();
    }

    fn restore_name(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.names.as_mut() else {
            return;
        };
        if review.composing(cx) {
            return;
        }
        let original = review.draft.0[review.active].original.clone();
        review.draft.edit(review.active, &original);
        review.too_long = false;
        review.clipboard_notice = None;
        input::sync_text(&review.trial, &original, w, cx);
        review
            .trial
            .update(cx, |f, cx| f.focus_and_select_all(w, cx));
        cx.notify();
    }

    fn review_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.names.as_ref() else {
            return;
        };
        if review.composing(cx) {
            return;
        }
        let m = e.keystroke.modifiers;
        if m.control || m.alt || m.platform {
            return;
        }
        match e.keystroke.key.as_str() {
            "escape" => self.close_names(w, cx),
            "tab" => {
                if m.shift {
                    w.focus_prev(cx);
                } else {
                    w.focus_next(cx);
                }
            }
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
            review.clipboard_notice = Some(tr("试填页不写入剪贴板"));
            w.prevent_default();
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn paste_name(&mut self, _: &input::Paste, w: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.names.as_mut() else {
            return;
        };
        w.prevent_default();
        cx.stop_propagation();
        if review.composing(cx) {
            return;
        }
        let Some(field) = [&review.trial, &review.directory]
            .into_iter()
            .find(|field| field.focus_handle(cx).is_focused(w))
        else {
            return;
        };
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let accepted = paste_single_line(&text, |value| {
            field.update(cx, |f, cx| f.replace_text_in_range(None, value, w, cx));
        });
        review.clipboard_notice = (!accepted).then(|| {
            platform_win::locale::pick(
                "含换行，未粘贴。请一次粘贴一行",
                "Paste skipped. Use a single line without line breaks.",
                "含換行，未貼上。請一次貼上一行",
            )
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::paste_single_line;

    #[test]
    fn pasting_lines_never_checks_a_silently_rewritten_name_or_destination() {
        for text in [
            "ab\r\ncd",
            "a\n",
            "\r.txt",
            "D:\\甲\n乙",
            "a\u{85}b",
            "\u{2028}",
            "\u{2029}",
        ] {
            assert!(!paste_single_line(text, |_| panic!(
                "must leave the field unchanged"
            )));
        }
        for text in ["a b.pdf", "a\tb.txt", "📎 ", "D:\\剪贴 资料"] {
            let mut field = String::new();
            assert!(paste_single_line(text, |v| field.push_str(v)));
            assert_eq!(field, text);
        }
    }
}
