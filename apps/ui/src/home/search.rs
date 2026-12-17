//! A search hit identifies an existing control. Never activate it when
//! navigating to it, including the two clipboard deletion controls.
use super::*;
use std::{cell::Cell, time::Duration};

/// Keep the original captions searchable when the display language changes.
/// The result still carries its unmodified key for focus and highlighting.
pub(super) fn terms(key: &str) -> String {
    let caption = tr(key);
    let mut terms = caption.to_lowercase();
    if caption != key {
        terms.push(' ');
        terms.push_str(&key.to_lowercase());
    }
    terms
}

pub(super) struct Highlight {
    label: &'static str,
    pending: Rc<Cell<bool>>,
    _expiry: gpui::Task<()>,
}

impl Home {
    pub(super) fn settings_scroll(&self) -> Option<&gpui::ScrollHandle> {
        match self.page {
            0 => self.quick_scroll.get(self.tab),
            1 => self.prompts.as_ref().map(|p| &p.scroll),
            2 => Some(&self.clipboard_scroll),
            3 => self.capture_scroll.get(self.tab),
            7 => Some(&self.general.scroll),
            8 => Some(&self.system.scroll),
            9 => Some(&self.usage_scroll),
            10 => Some(&self.local_search_scroll),
            11 => Some(&self.video_scroll),
            _ => None,
        }
    }

    pub(super) fn open_hit(
        &mut self,
        page: usize,
        tab: usize,
        name: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = match page {
            0 if name == PAGES[page].0 => self.quick_tab,
            3 if name == PAGES[page].0 => self.capture_form.tab,
            _ => tab,
        };
        self.navigate(page, tab, w, cx);
        if page == 9 {
            if let Some(usage) = &self.usage {
                usage.update(cx, |usage, cx| usage.focus_hit(name, w, cx));
            }
            return;
        }
        if page == 10 {
            if let Some(settings) = &self.local_search {
                settings.update(cx, |settings, cx| settings.focus_hit(name, w, cx));
            }
            return;
        }
        if page == 11 {
            if let Some(page) = &self.video_page {
                page.update(cx, |page, cx| page.focus_hit(name, w, cx));
            }
            return;
        }
        if self.settings_scroll().is_none() || name == PAGES[page].0 {
            return;
        }
        // The installed engine determines which OCR rows actually exist.
        // Wait for their layout before focusing a field or starting the timer.
        if page == 3
            && tab == 1
            && self.general.ocr_enabled()
            && matches!(self.capture_form.ocr.engine, ocr::Engine::Checking)
        {
            self.capture_form.ocr.pending_hit = Some(name);
            return;
        }
        self.highlight_hit(page, tab, name, w, cx);
    }

    pub(super) fn highlight_hit(
        &mut self,
        page: usize,
        tab: usize,
        name: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if page == 0 {
            if tab != 0 && name == TABS[tab] {
                w.focus(&self.quick_focus[tab], cx);
                return;
            }
            if tab == SHORTCUTS_TAB
                && let Some((_, (cmd, _, _, _))) = quick_commands().find(|(_, row)| row.1 == name)
                && let Some(i) = KEY_COMMANDS.iter().position(|&key| key == cmd)
            {
                w.focus(&self.key_focus[i], cx);
            }
        }
        let label = match (page, name) {
            (1, "跳转 · 打开链接") => "跳转",
            (2, "记录文本和链接") => "记录文本与链接",
            (2, "记录图片") => "记录静态图片",
            (2, "记录文件") => "记录复制的文件（仅保存路径）",
            (2, "清空全部记录（含置顶）") => "清空普通记录",
            (3, "识别模型") if !self.general.ocr_enabled() => "运行状态",
            (3, "文字方向检测" | "启动时预热 OCR" | "最低置信度")
                if !self.general.ocr_enabled()
                    || !matches!(self.capture_form.ocr.engine, ocr::Engine::Paddle(_)) =>
            {
                "运行状态"
            }
            (_, name) => name,
        };
        let field = match (page, label) {
            (1, "翻译提示词") => self.prompts.as_ref().map(|p| &p.translate),
            (1, "解释提示词") => self.prompts.as_ref().map(|p| &p.explain),
            (2, _) => self.clips.input_for(label),
            (3, "截图选区遮罩") => Some(&self.mask),
            (3, "截图导出目录") => Some(&self.folders[Folder::Export as usize].path),
            (3, "截图历史存储目录") => Some(&self.folders[Folder::History as usize].path),
            (3, "历史数量上限") => Some(&self.shot_limit),
            (3, "最低置信度") => Some(&self.capture_form.ocr.confidence),
            (3, _) => self.capture_form.input_for(label),
            (7, _) => self.general.skin_field(label),
            (8, "备份密码") => self.archive_field(),
            (8, _) => self.system.bridge_field(label),
            _ => None,
        };
        if let Some(input) = field {
            w.focus(&input.focus_handle(cx), cx);
        }
        let timer = cx.background_executor().timer(Duration::from_millis(1800));
        let expiry = cx.spawn_in(w, async move |home, cx| {
            timer.await;
            let _ = home.update_in(cx, |home, _, cx| {
                home.highlight = None;
                cx.notify();
            });
        });
        self.highlight = Some(Highlight {
            label,
            pending: Rc::new(Cell::new(true)),
            _expiry: expiry,
        });
        cx.notify();
    }

    pub(super) fn spot(&self, label: &str, row: Div) -> Div {
        let Some(hit) = self.highlight.as_ref().filter(|h| h.label == label) else {
            return row;
        };
        let Some(scroll) = self.settings_scroll() else {
            return row;
        };
        let row = row.bg(rgb(0xe5f1ff)).border_color(rgb(0x4184cd));
        if !hit.pending.get() {
            return row;
        }
        // Resolve against the newly laid out row instead of counting rows.
        // Reordering, DPI changes and multiline prompts all change its bounds.
        let pending = Rc::downgrade(&hit.pending);
        let scroll = scroll.clone();
        row.on_children_prepainted(move |children, w, _| {
            let Some(first) = children.first() else {
                return;
            };
            let Some(flag) = pending.upgrade() else {
                return;
            };
            if !flag.replace(false) {
                return;
            }
            let mut offset = scroll.offset();
            offset.y += scroll.bounds().center().y - first.center().y;
            let scroll = scroll.clone();
            let live = pending.clone();
            w.on_next_frame(move |w, _| {
                if live.upgrade().is_some() {
                    scroll.set_offset(offset);
                    w.refresh();
                }
            });
        })
    }
}
