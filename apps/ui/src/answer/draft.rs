//! Match the result window's textarea without retaining edits across questions.
use super::*;
use input::TextInput;
use std::{collections::VecDeque, ops::Range, time::Instant};

#[derive(Default)]
struct Draft {
    text: String,
    selection: Range<usize>,
}

#[derive(Default)]
pub(super) struct Edits {
    current: Draft,
    undo: VecDeque<Draft>,
    redo: Vec<Draft>,
    typing: Option<Instant>,
}

impl Edits {
    // The original sets textarea.value on quote and on acceptance of a turn.
    // Neither operation should make a previous question available to Ctrl+Z.
    pub(super) fn reset(&mut self, value: &str) {
        let end = value.encode_utf16().count();
        *self = Self {
            current: Draft {
                text: value.to_owned(),
                selection: end..end,
            },
            ..Self::default()
        };
    }

    pub(super) fn observe(
        &mut self,
        field: &mut TextInput,
        w: &mut Window,
        cx: &mut Context<TextInput>,
    ) -> bool {
        if field.composing() {
            self.typing = None;
            return false;
        }
        let Some(mut selection) = field.selected_text_range(false, w, cx).map(|s| s.range) else {
            return false;
        };
        let text = field.query();
        if clip(text, MAX_QUESTION).len() != text.len() {
            // A paste or IME commit can replace a selection in the middle.
            // Discard excess inserted units, leaving the old suffix untouched.
            let before = clip(text, selection.end);
            let suffix = text[before.len()..].encode_utf16().count();
            let kept = clip(before, MAX_QUESTION.saturating_sub(suffix));
            let caret = kept.encode_utf16().count();
            field.replace_text_in_range(Some(caret..selection.end), "", w, cx);
            selection = caret..caret;
        }
        let text = field.query();
        if self.current.text == text {
            if self.current.selection != selection {
                self.typing = None;
                self.current.selection = selection;
            }
            return false;
        }
        let old = &self.current;
        let typed = old.selection.is_empty()
            && selection.is_empty()
            && selection.start > old.selection.end
            && selection.start - old.selection.end <= 2
            && text.len() > old.text.len()
            && {
                let prefix = clip(text, selection.start);
                let added = &prefix[clip(prefix, old.selection.end).len()..];
                added.chars().count() == 1 && added != "\n"
            };
        let merge = typed
            && self
                .typing
                .is_some_and(|t| t.elapsed() < Duration::from_secs(1));
        self.typing = typed.then(Instant::now);
        self.redo.clear();
        let next = Draft {
            text: text.to_owned(),
            selection,
        };
        let previous = std::mem::replace(&mut self.current, next);
        if !merge {
            if self.undo.len() == 32 {
                self.undo.pop_front();
            }
            self.undo.push_back(previous);
        }
        true
    }

    pub(super) fn restore(
        &mut self,
        redo: bool,
        field: &mut TextInput,
        w: &mut Window,
        cx: &mut Context<TextInput>,
    ) {
        self.typing = None;
        if redo {
            let Some(next) = self.redo.pop() else { return };
            self.undo
                .push_back(std::mem::replace(&mut self.current, next));
        } else {
            let Some(prev) = self.undo.pop_back() else {
                return;
            };
            self.redo.push(std::mem::replace(&mut self.current, prev));
        }
        let end = field.query().encode_utf16().count();
        field.replace_text_in_range(Some(0..end), &self.current.text, w, cx);
        field.set_selected_text_range(self.current.selection.clone(), w, cx);
    }
}
