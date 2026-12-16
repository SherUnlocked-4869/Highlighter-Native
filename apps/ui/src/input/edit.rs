//! UTF-8 document state for both fields. The IME supplies UTF-16 ranges.
use super::{Range, SharedString, utf8_range};

pub(super) enum Change {
    Commit,
    Preedit(Option<Range<usize>>),
}

#[derive(Clone)]
pub(super) struct Value {
    pub content: SharedString,
    pub selected_range: Range<usize>,
    pub selection_reversed: bool,
}

pub(super) struct Composition {
    pub range: Range<usize>,
    original: Value,
}

impl Value {
    pub fn replace(
        &mut self,
        marked: &mut Option<Composition>,
        range_utf16: Option<Range<usize>>,
        text: &str,
        change: Change,
    ) {
        // The Windows backend sends either an empty composition update or
        // replace_text_in_range(None, "") on cancellation. An explicit edit
        // range still takes precedence, including ordinary range deletion.
        if text.is_empty()
            && range_utf16.is_none()
            && (self.cancel(marked) || matches!(change, Change::Preedit(_)))
        {
            return;
        }
        let range = range_utf16
            .map(|r| utf8_range(&self.content, &r))
            .or_else(|| marked.as_ref().map(|m| m.range.clone()))
            .unwrap_or_else(|| self.selected_range.clone());
        let end = range.start + text.len();
        let selected = match change {
            Change::Preedit(selected) if !text.is_empty() => {
                if let Some(active) = marked {
                    active.range = range.start..end;
                } else {
                    // A single shared snapshot, never a chain of previous preedits.
                    *marked = Some(Composition {
                        range: range.start..end,
                        original: self.clone(),
                    });
                }
                selected.map(|r| {
                    let local = utf8_range(text, &r);
                    range.start + local.start..range.start + local.end
                })
            }
            _ => {
                *marked = None;
                None
            }
        };
        self.content =
            (self.content[..range.start].to_owned() + text + &self.content[range.end..]).into();
        self.selected_range = selected.unwrap_or(end..end);
        self.selection_reversed = false;
    }

    pub fn cancel(&mut self, marked: &mut Option<Composition>) -> bool {
        let Some(active) = marked.take() else {
            return false;
        };
        *self = active.original;
        true
    }
}

#[test]
fn interrupted_preedit_restores_original_selection_until_commit() {
    let mut field = Value {
        content: "甲🧪旧文乙".into(),
        selected_range: "甲🧪".len().."甲🧪旧文".len(),
        selection_reversed: true,
    };
    let original = field.clone();
    let mut marked = None;
    let restored = |field: &Value| {
        assert_eq!(field.content, original.content);
        assert_eq!(field.selected_range, original.selected_range);
        assert!(field.selection_reversed);
    };
    field.replace(&mut marked, None, "zhong", Change::Preedit(Some(3..3)));
    field.replace(&mut marked, None, "中😀", Change::Preedit(Some(1..2)));
    assert_eq!(&field.content[field.selected_range.clone()], "😀");
    field.replace(&mut marked, None, "", Change::Preedit(None));
    restored(&field);
    assert!(marked.is_none());
    field.replace(&mut marked, None, "pin", Change::Preedit(None));
    field.replace(&mut marked, None, "", Change::Commit);
    restored(&field);
    field.replace(&mut marked, None, "ni", Change::Preedit(None));
    assert!(field.cancel(&mut marked));
    restored(&field);
    field.replace(&mut marked, None, "xin", Change::Preedit(None));
    field.replace(&mut marked, None, "新", Change::Commit);
    assert!(!field.cancel(&mut marked));
    assert_eq!(field.content.as_ref(), "甲🧪新乙");
    assert_eq!(field.selected_range, 10..10);
    assert!(!field.selection_reversed);
    field.replace(&mut marked, Some(3..4), "", Change::Commit);
    assert_eq!(field.content.as_ref(), "甲🧪乙");
}
