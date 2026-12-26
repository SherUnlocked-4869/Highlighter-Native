use highlighter_host::comparison::proofread::{
    MAX_CORRECTIONS, MAX_ITEMS, MAX_UNITS, Open, Passage, Recheck, Selection,
};
use platform_win::locale::pick;

pub(super) struct Draft {
    pub original: Vec<Passage>,
    initial: Vec<String>,
    pub reselecting: bool,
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
        let mut previous = std::collections::HashMap::new();
        if (!open.reselecting && !open.corrections.is_empty())
            || open
                .corrections
                .iter()
                .map(|p| p.text.encode_utf16().count())
                .sum::<usize>()
                > MAX_CORRECTIONS
        {
            return None;
        }
        for p in open.corrections {
            if !ids.contains(&p.id)
                || p.text.contains('\0')
                || p.text.trim().is_empty()
                || previous.insert(p.id, p.text).is_some()
            {
                return None;
            }
        }
        let initial: Vec<String> = open
            .items
            .iter()
            .map(|p| previous.remove(&p.id).unwrap_or_else(|| p.text.clone()))
            .collect();
        Some(Self {
            text: initial.clone(),
            initial,
            reselecting: open.reselecting,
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
        self.text != self.initial
    }

    pub fn count(&self) -> usize {
        self.checked.iter().filter(|&&v| v).count()
    }

    pub fn unchecked_edits(&self) -> bool {
        self.text
            .iter()
            .enumerate()
            .any(|(i, value)| !self.checked[i] && self.initial[i] != *value)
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
                n.saturating_sub(self.initial[i].len())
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

    pub fn selection(&self) -> Result<Selection, &'static str> {
        if self.count() == 0 {
            return Err(pick(
                "请先勾选要使用的段落",
                "Select a passage first.",
                "請先勾選要使用的段落",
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
        Ok(selection)
    }

    pub fn review(&mut self) -> Result<(), &'static str> {
        if self.recipient.trim().is_empty() || self.submitting {
            return Err(pick(
                "接收方暂不可用，请先检查翻译设置",
                "Recipient unavailable. Check translation settings.",
                "接收方暫時無法使用，請先檢查翻譯設定",
            ));
        }
        let selection = self.selection()?;
        let total = self
            .original
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let corrected = if self.checked[i] {
                    self.text[i].trim()
                } else {
                    &self.initial[i]
                };
                if corrected == row.text {
                    0
                } else {
                    corrected.encode_utf16().count()
                }
            })
            .sum::<usize>();
        if total > MAX_CORRECTIONS {
            return Err(pick(
                "保留的校对文字已达上限，请缩短校对内容",
                "Saved corrections exceed the limit. Shorten your edits.",
                "保留的校對文字已達上限，請縮短校對內容",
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

    fn opening() -> Open {
        Open {
            revision: 7,
            recipient: "test".into(),
            owner: 0,
            omitted: 1,
            corrections: vec![],
            reselecting: false,
            items: [3, 9, 5]
                .map(|id| Passage {
                    id,
                    text: format!("Original {id}"),
                })
                .into(),
        }
    }

    fn draft() -> Draft {
        Draft::new(opening()).unwrap()
    }

    #[test]
    fn task_offer_uses_corrections_without_translating_or_discarding_unchecked_edits() {
        let mut d = draft();
        d.recipient.clear();
        d.change(0, "私有草稿").unwrap();
        d.change(1, "确认过的文字").unwrap();
        d.checked[1] = true;
        let local = d.selection().unwrap();
        assert_eq!(local.items.len(), 1);
        assert_eq!(local.items[0].text, "确认过的文字");
        assert_eq!(local.items[0].id, 9);
        assert!(d.review().is_err());
        assert!(d.preview.is_none());
        assert!(d.unchecked_edits());
    }

    #[test]
    fn previous_text_is_local_only_and_reopening_never_carries_consent() {
        let mut open = opening();
        open.reselecting = true;
        open.corrections.push(Passage {
            id: 3,
            text: "prior".into(),
        });
        let mut d = Draft::new(open).unwrap();
        assert_eq!(d.text[0], "prior");
        assert_eq!(d.original[0].text, "Original 3");
        assert!(!d.dirty() && d.count() == 0);
        assert!(d.review().is_err());
        d.checked[1] = true;
        d.review().unwrap();
        let items = d.preview.unwrap().items;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, 9);
        let mut unknown = opening();
        unknown.reselecting = true;
        unknown.corrections.push(Passage {
            id: 4,
            text: "missing id".into(),
        });
        assert!(Draft::new(unknown).is_none());
    }

    #[test]
    fn only_selected_corrections_can_be_confirmed_and_retargeting_requires_new_review() {
        let mut d = draft();
        assert!(d.review().is_err());
        d.checked[1] = true;
        d.change(0, "edited but unchecked").unwrap();
        assert!(d.unchecked_edits());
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
