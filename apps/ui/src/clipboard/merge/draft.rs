//! Ordering and byte limits are independent of filtering and pagination.
//! Only a preview or a confirmation may fetch protected original text.
use super::*;
use std::{
    ops::Range,
    sync::atomic::{AtomicBool, Ordering},
};
use unicode_segmentation::UnicodeSegmentation;

pub(super) const MAX: usize = 20;
pub(in crate::clipboard) const LIMIT: usize = 256 * 1024;
pub(super) const STALE: &str = "记录或来源已变化，请重新选择";
pub(super) const POLICY: &str = "剪贴板规则已变化，请重新合并";
const EXCLUDED: &str = "无法核对来源或来源已被排除";
const TOO_LARGE: &str = "含分隔符超过 256 KiB，请减少选择";
const WRONG: &str = "仅支持 2 至 20 条纯文本";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum Separator {
    #[default]
    Line,
    Blank,
    Space,
    Comma,
}
impl Separator {
    pub(super) const ALL: [Self; 4] = [Self::Line, Self::Blank, Self::Space, Self::Comma];
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Line => "换行",
            Self::Blank => "空行",
            Self::Space => "空格",
            Self::Comma => "逗号",
        }
    }
    fn value(self) -> &'static str {
        match self {
            Self::Line => "\r\n",
            Self::Blank => "\r\n\r\n",
            Self::Space => " ",
            Self::Comma => ",",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Choice {
    pub(super) id: usize,
    pub(super) source: Option<Arc<str>>,
}

impl Choice {
    fn of(item: &Item, policy: &prefs::ClipboardPolicy) -> Result<Self, &'static str> {
        if item.kind() != Category::Text || item.id == 0 {
            return Err(WRONG);
        }
        let source = item.source.as_deref();
        if source.is_some_and(|s| !native::valid_source(s))
            || (!policy.excluded.is_empty()
                && source.is_none_or(|s| policy.excluded.iter().any(|name| name == s)))
        {
            return Err(EXCLUDED);
        }
        Ok(Self {
            id: item.id,
            source: item.source.clone(),
        })
    }
}

#[derive(Default)]
pub(super) struct Order {
    pub(super) choices: Vec<Choice>,
    pub(super) sep: Separator,
}

impl Order {
    pub(super) fn number(&self, id: usize) -> Option<usize> {
        self.choices.iter().position(|c| c.id == id).map(|n| n + 1)
    }

    pub(super) fn toggle(
        &mut self,
        item: &Item,
        policy: &prefs::ClipboardPolicy,
    ) -> Result<(), &'static str> {
        if let Some(n) = self.number(item.id) {
            self.choices.remove(n - 1);
        } else {
            if self.choices.len() >= MAX {
                return Err(WRONG);
            }
            self.choices.push(Choice::of(item, policy)?);
        }
        Ok(())
    }

    pub(super) fn verify(
        &self,
        history: &History,
        policy: &prefs::ClipboardPolicy,
    ) -> Result<(), &'static str> {
        if !(2..=MAX).contains(&self.choices.len()) {
            return Err(WRONG);
        }
        for (n, expected) in self.choices.iter().enumerate() {
            let item = history.get(expected.id).ok_or(STALE)?;
            if self.number(item.id) != Some(n + 1) || &Choice::of(item, policy)? != expected {
                return Err(STALE);
            }
        }
        Ok(())
    }

    pub(super) fn request(
        &self,
        history: &History,
        policy: &prefs::ClipboardPolicy,
    ) -> Result<Request, &'static str> {
        self.checked_request(history, policy, true)
    }

    pub(super) fn pair(
        &self,
        history: &History,
        policy: &prefs::ClipboardPolicy,
    ) -> Result<Request, &'static str> {
        if self.choices.len() != 2 {
            return Err(STALE);
        }
        self.checked_request(history, policy, false)
    }

    fn checked_request(
        &self,
        history: &History,
        policy: &prefs::ClipboardPolicy,
        join: bool,
    ) -> Result<Request, &'static str> {
        self.verify(history, policy)?;
        let mut bytes = if join {
            self.sep.value().len() * (self.choices.len() - 1)
        } else {
            0
        };
        let mut items = Vec::with_capacity(self.choices.len());
        for c in &self.choices {
            let item = history.get(c.id).ok_or(STALE)?;
            let size = match &item.content {
                Content::Text(v) => v.len(),
                Content::Saved(record) => record.cost(),
                _ => return Err(WRONG),
            };
            bytes = bytes
                .checked_add(size)
                .filter(|&n| n <= LIMIT)
                .ok_or_else(|| {
                    if join {
                        TOO_LARGE
                    } else {
                        platform_win::locale::pick(
                            "两条原文合计超过 256 KiB，未完成比较",
                            "The two records exceed 256 KiB. Comparison unavailable.",
                            "兩段原文合計超過 256 KiB，未完成比較",
                        )
                    }
                })?;
            items.push(item.content.clone());
        }
        Ok(Request {
            items,
            sep: self.sep,
            bytes,
        })
    }
}

pub(super) struct Request {
    items: Vec<Content>,
    sep: Separator,
    bytes: usize,
}

impl Request {
    // Unlike merge, never add separators or normalize line endings.
    pub(super) fn read_pair(self, stop: &AtomicBool) -> Result<[String; 2], &'static str> {
        let mut parts = self
            .items
            .into_iter()
            .map(|item| Self::original(item, stop));
        let pair = [parts.next().ok_or(STALE)??, parts.next().ok_or(STALE)??];
        if parts.next().is_some()
            || pair[0].len().checked_add(pair[1].len()) != Some(self.bytes)
            || self.bytes > LIMIT
            || stop.load(Ordering::Acquire)
        {
            return Err(STALE);
        }
        Ok(pair)
    }

    fn original(item: Content, stop: &AtomicBool) -> Result<String, &'static str> {
        if stop.load(Ordering::Acquire) {
            return Err(STALE);
        }
        let value = match item {
            Content::Saved(record) => record.original()?,
            other => other,
        };
        let Content::Text(text) = value else {
            return Err(WRONG);
        };
        if text.trim().is_empty() || text.contains('\0') {
            return Err(WRONG);
        }
        Ok(text)
    }

    pub(super) fn read(self, stop: &AtomicBool) -> Result<String, &'static str> {
        let mut result = String::with_capacity(self.bytes.min(LIMIT));
        for (i, item) in self.items.into_iter().enumerate() {
            let text = Self::original(item, stop)?;
            if i > 0 {
                result.push_str(self.sep.value());
            }
            if text.len() > LIMIT.saturating_sub(result.len()) {
                return Err(TOO_LARGE);
            }
            result.push_str(&text);
        }
        if result.len() != self.bytes || result.len() > LIMIT || stop.load(Ordering::Acquire) {
            return Err(STALE);
        }
        Ok(result)
    }
}

pub(super) struct Document {
    pub(super) text: Arc<str>,
    pub(super) pages: Vec<Range<usize>>,
}

impl Document {
    pub(super) fn new(text: String) -> Self {
        // Bound each GPUI layout even for one very long line. Page boundaries
        // preserve the exact payload, including CRLF and emoji sequences.
        let mut start = 0;
        let mut pages = Vec::new();
        let mut lines = 0;
        for (offset, grapheme) in text.grapheme_indices(true) {
            if offset > start && (offset + grapheme.len() - start > 4096 || lines >= 120) {
                pages.push(start..offset);
                start = offset;
                lines = 0;
            }
            lines += usize::from(grapheme.contains(['\n', '\r']));
        }
        pages.push(start..text.len());
        Self {
            text: text.into(),
            pages,
        }
    }

    pub(super) fn checked(
        &self,
        request: Request,
        stop: &AtomicBool,
    ) -> Result<native::Prepared, &'static str> {
        let fresh = request.read(stop)?;
        if fresh != self.text.as_ref() {
            return Err(STALE);
        }
        native::prepare_merged(&fresh)
    }
}
