use highlighter_host::comparison::proofread::{
    MAX_ITEMS, MAX_UNITS, Open, Passage, Recheck, Selection,
};
use platform_win::locale::pick;

pub(super) struct Draft {
    pub original: Vec<Passage>,
    pub text: Vec<String>,
    pub checked: Vec<bool>,
    pub recipient: String,
    pub omitted: usize,
    pub revision: u64,
    pub preview: Option<Selection>,
    pub submitting: bool,
}

impl Draft {
    pub fn new(open: Open) -> Option<Self> {
        let len = open.items.len();
        let mut ids = std::collections::HashSet::new();
        if len == 0
            || len > MAX_ITEMS
            || open.recipient.is_empty()
            || !open
                .items
                .iter()
                .all(|item| ids.insert(item.id) && !item.text.contains('\0'))
        {
            return None;
        }
        Some(Self {
            text: open.items.iter().map(|p| p.text.clone()).collect(),
            original: open.items,
            checked: vec![false; len],
            recipient: open.recipient,
            omitted: open.omitted,
            revision: open.revision,
            preview: None,
            submitting: false,
        })
    }

    pub fn dirty(&self) -> bool {
        self.text
            .iter()
            .zip(&self.original)
            .any(|(new, old)| *new != old.text)
    }

    pub fn count(&self) -> usize {
        self.checked.iter().filter(|&&v| v).count()
    }

    pub fn change(&mut self, index: usize, text: &str) -> Result<(), &'static str> {
        if self.submitting || self.preview.is_some() || self.text[index] == text {
            return Ok(());
        }
        // Bound even the unchecked edits left behind while switching rows.
        let extra: usize = self
            .text
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let n = if i == index { text.len() } else { v.len() };
                n.saturating_sub(self.original[i].text.len())
            })
            .sum();
        if text.contains('\0') || extra > 4 * MAX_UNITS {
            return Err(pick(
                "校对文字过长或包含无效字符",
                "The edit is too long or contains invalid characters.",
                "校對文字過長或含有無效字元",
            ));
        }
        self.text[index] = text.to_owned();
        Ok(())
    }

    pub fn review(&mut self) -> Result<(), &'static str> {
        if self.recipient.trim().is_empty() || self.submitting {
            return Err(pick(
                "接收方暂不可用，请先检查翻译设置",
                "Recipient unavailable. Check translation settings.",
                "接收方暫時無法使用，請先檢查翻譯設定",
            ));
        }
        if self.count() == 0 {
            return Err(pick(
                "请先勾选要翻译的段落",
                "Select a passage first.",
                "請先勾選要翻譯的段落",
            ));
        }
        let selection = Selection {
            revision: self.revision,
            items: self
                .original
                .iter()
                .enumerate()
                .filter(|(i, _)| self.checked[*i])
                .map(|(i, row)| Passage {
                    id: row.id,
                    text: self.text[i].trim().to_owned(),
                })
                .collect(),
        };
        if !selection.valid() {
            return Err(pick(
                "勾选的段落不能为空，合计最多 32,768 个 UTF-16 单元",
                "Selected passages cannot be empty or exceed 32,768 UTF-16 units in total.",
                "勾選的段落不能為空，合計最多 32,768 個 UTF-16 單元",
            ));
        }
        self.preview = Some(selection);
        Ok(())
    }

    pub fn recheck(&mut self, reply: Recheck) -> String {
        self.preview = None;
        self.submitting = false;
        self.recipient = reply.recipient;
        self.revision = reply.revision;
        reply.message
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> Draft {
        Draft::new(Open {
            revision: 7,
            recipient: "test".into(),
            owner: 0,
            omitted: 1,
            items: [3, 9, 5]
                .map(|id| Passage {
                    id,
                    text: format!("Original {id}"),
                })
                .into(),
        })
        .unwrap()
    }

    #[test]
    fn only_selected_corrections_can_be_confirmed_and_retargeting_requires_new_review() {
        let mut d = draft();
        assert!(d.review().is_err());
        d.checked[1] = true;
        d.change(0, "edited but unchecked").unwrap();
        d.change(1, "   ").unwrap();
        assert!(d.review().is_err());
        d.change(1, "reviewed").unwrap();
        assert!(d.dirty());
        d.review().unwrap();
        let preview = d.preview.as_ref().unwrap();
        assert_eq!(preview.items.len(), 1);
        assert_eq!(preview.items[0].id, 9);
        assert_eq!(preview.items[0].text, "reviewed");
        assert_eq!(d.original[1].text, "Original 9");
        d.submitting = true;
        d.recheck(Recheck {
            revision: 8,
            recipient: "other".into(),
            message: "changed".into(),
        });
        assert!(d.preview.is_none() && !d.submitting);
        assert_eq!(d.recipient, "other");
        d.review().unwrap();
        assert_eq!(d.preview.as_ref().unwrap().revision, 8);
        assert_eq!(d.text[1], "reviewed");
    }

    #[test]
    fn cannot_confirm_an_empty_recipient_or_resubmit_a_pending_message() {
        let mut d = draft();
        d.checked[0] = true;
        d.submitting = true;
        assert!(d.review().is_err());
        d.recheck(Recheck {
            revision: 9,
            recipient: String::new(),
            message: "unavailable".into(),
        });
        assert!(d.review().is_err());
        assert!(d.preview.is_none());
    }

    #[test]
    fn rejected_edits_and_oversized_selections_do_not_create_an_outgoing_message() {
        let mut d = draft();
        d.checked[1] = true;
        assert!(d.change(1, "a\0b").is_err());
        assert!(!d.dirty());
        d.change(1, &"x".repeat(MAX_UNITS + 1)).unwrap();
        assert!(d.review().is_err());
        assert!(d.preview.is_none());
    }
}
