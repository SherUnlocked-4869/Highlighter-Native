use super::*;
use crate::panel_chrome::{self, quiet};
use gpui::ScrollHandle;

impl Panel {
    pub(super) fn return_to_order(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = &mut self.merge else {
            return;
        };
        if m.reviewing() || m.work.is_some() {
            m.invalidate();
            self.invalidate_intent();
            self.nav.scroll = ScrollHandle::new();
            self.reveal_selection();
            w.focus(self.nav.handle(Stop::History), cx);
            cx.notify();
        } else {
            self.exit_merge(w, cx);
        }
    }

    fn merge_page(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(m) = &mut self.merge else {
            return;
        };
        if m.work.is_some() {
            return;
        }
        if m.comparison.is_some() {
            return self.move_compare(compare::Command::Step(step), cx);
        }
        if let Some(view) = &mut m.proof {
            let next = view
                .page
                .saturating_add_signed(step)
                .min(view.document.pages.len() - 1);
            if view.page != next {
                view.page = next;
                view.shown = Rc::default();
                self.nav.scroll = ScrollHandle::new();
                self.invalidate_intent();
                cx.notify();
            }
        }
    }

    pub(in crate::clipboard) fn merge_key(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(m) = &self.merge else {
            return;
        };
        let review = m.reviewing();
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let stop = self.nav.focused(w);
        if key == "escape" && !mods.modified() {
            cx.stop_propagation();
            if !event.is_held {
                self.return_to_order(w, cx);
            }
        } else if key == "enter" && mods == Modifiers::control() {
            cx.stop_propagation();
            if !event.is_held && m.comparison.is_none() {
                self.request_merge(review, w, cx);
            }
        } else if key == "tab" {
            self.navigate(event, w, cx);
        } else if review {
            if mods.modified() {
                return;
            }
            match key {
                "left" | "right" => {
                    cx.stop_propagation();
                    self.merge_page(if key == "left" { -1 } else { 1 }, cx);
                }
                "pageup" | "pagedown" | "home" | "end" => {
                    cx.stop_propagation();
                    self.scroll_sheet(key, cx);
                }
                "enter" | "space" if event.is_held => cx.stop_propagation(),
                _ => (),
            }
        } else if key == "f" && mods == Modifiers::control() {
            cx.stop_propagation();
            if !event.is_held {
                self.focus_search(w, cx);
            }
        } else if !mods.modified()
            && ((stop == Some(Stop::History) && matches!(key, "enter" | "space" | "delete"))
                || (stop == Some(Stop::Search) && key == "enter"))
        {
            cx.stop_propagation();
            if !event.is_held
                && key != "delete"
                && let Some(id) = self.selected
            {
                self.check_merge(id, w, cx);
            }
        } else if !mods.modified() {
            self.navigate(event, w, cx);
        }
    }

    pub(super) fn merge_title(&self, m: &Mode, cx: &mut Context<Self>) -> Div {
        let p = self.nav.palette;
        let n = m.order.choices.len();
        let title = if m.comparison.is_some() {
            platform_win::locale::pick("比较文本", "Compare text", "比較文字")
        } else if m.reviewing() {
            tr("复核合并")
        } else {
            tr("合并文本")
        };
        panel_chrome::title(p, title, format!("{n} / 20")).child(
            panel_chrome::close(p, self.nav.button(Stop::Close, "close-merge", "×", false))
                .on_click(cx.listener(|this, _, w, cx| this.hide(w, cx))),
        )
    }

    pub(in crate::clipboard) fn merge_header(&self, w: &Window, cx: &mut Context<Self>) -> Div {
        let Some(m) = &self.merge else { return div() };
        let p = self.nav.palette;
        let revision = self.intent;
        let status = if let Some(e) = m.error {
            tr(e)
        } else if m.work.is_some() {
            tr("正在核对原文…")
        } else {
            tr("空格勾选，Ctrl+Enter 复核，Esc 取消")
        };
        let search = panel_chrome::field(p, self.nav.handle(Stop::Search).is_focused(w))
            .mx(px(14.))
            .mt(px(5.))
            .h(panel_chrome::FIELD_HEIGHT)
            .flex()
            .items_center()
            .child(div().flex_1().min_w_0().child(self.search.clone()));
        let options = div()
            .mx(px(14.))
            .h(px(43.))
            .flex()
            .gap(px(5.))
            .items_center()
            .children(
                Separator::ALL
                    .into_iter()
                    .zip([
                        Stop::MergeLine,
                        Stop::MergeBlank,
                        Stop::MergeSpace,
                        Stop::MergeComma,
                    ])
                    .map(|(sep, stop)| {
                        let on = sep == m.order.sep;
                        self.nav
                            .button(stop, (sep.label(), revision), sep.label(), on)
                            .flex_1()
                            .px(px(4.))
                            .aria_toggled(if on { Toggled::True } else { Toggled::False })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if revision == this.intent
                                    && let Some(m) = &mut this.merge
                                    && !m.reviewing()
                                {
                                    m.invalidate();
                                    m.order.sep = sep;
                                    this.invalidate_intent();
                                    cx.notify();
                                }
                            }))
                    }),
            );
        div()
            .flex_none()
            .flex()
            .flex_col()
            .child(self.merge_title(m, cx))
            .child(panel_chrome::status(
                p,
                "merge-status",
                if m.error.is_some() {
                    p.danger
                } else {
                    p.accent
                },
                status.into(),
            ))
            .child(search)
            .child(options)
    }

    fn merged_task(&mut self, revision: u64, w: &Window, cx: &mut Context<Self>) {
        if revision != self.intent || !w.is_window_active() || self.parked || self.publishing
            || !self.search_ready(cx) || isolated_mode()
        {
            return;
        }
        let Some(m) = self.merge.as_ref() else { return; };
        let Some(proof) = m.proof.as_ref().filter(|p| p.shown.get() && m.work.is_none()) else {
            return;
        };
        // Only the reviewed, immutable text is offered. This branch never
        // captures a clipboard destination and never confirms a copy.
        let result = m.same_policy()
            .and_then(|_| m.order.verify(&self.history, &m.policy))
            .and_then(|_| task_transfer::draft(&proof.document.text))
            .and_then(|draft| crate::todo::import::present(w, draft));
        if let Err(reason) = result {
            self.merge_error(reason, cx);
        }
    }

    pub(in crate::clipboard) fn merge_footer(&self, w: &Window, cx: &mut Context<Self>) -> Div {
        let Some(m) = &self.merge else { return div() };
        let p = self.nav.palette;
        let (footer, padding) = panel_chrome::footer(p, w);
        let revision = self.intent;
        let review = m.reviewing();
        let ready = m.work.is_none() && (2..=draft::MAX).contains(&m.order.choices.len());
        let label = if m.work.is_some() {
            "正在核对原文…"
        } else if review {
            "确认复制"
        } else {
            "预览合并"
        };
        footer
            .child(
                self.nav
                    .button(
                        Stop::MergeBack,
                        ("merge-back", revision),
                        if review { "继续选择" } else { "取消" },
                        false,
                    )
                    .px(padding)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if this.intent == revision {
                            this.return_to_order(w, cx);
                        }
                    })),
            )
            .when(!review, |v| {
                v.child(
                    quiet(
                        p,
                        self.nav.button(
                            Stop::MergeReset,
                            ("merge-reset", revision),
                            "清空选择",
                            false,
                        ),
                    )
                    .px(padding)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if revision == this.intent
                            && let Some(m) = &mut this.merge
                        {
                            m.invalidate();
                            m.order.choices.clear();
                            this.invalidate_intent();
                            cx.notify();
                        }
                    })),
                )
            })
            .child(div().flex_1())
            .when(!review && ready && m.order.choices.len() == 2, |v| {
                v.child(
                    self.nav
                        .button(
                            Stop::Todo,
                            ("compare-text", revision),
                            platform_win::locale::pick("比较", "Compare", "比較"),
                            false,
                        )
                        .px(padding)
                        .on_click(cx.listener(move |this, e: &gpui::ClickEvent, w, cx| {
                            if revision == this.intent && e.click_count() <= 1 {
                                this.request_comparison(w, cx);
                            }
                        })),
                )
            })
            .when(review && ready, |v| {
                v.child(
                    self.nav
                        .button(Stop::Todo, ("merge-todo", revision), "转为待办", false)
                        .px(padding)
                        .on_click(cx.listener(move |this, e: &gpui::ClickEvent, w, cx| {
                            if e.click_count() <= 1 {
                                this.merged_task(revision, w, cx);
                            }
                        })),
                )
            })
            .child(
                self.nav
                    .button(
                        Stop::MergeStart,
                        (
                            if review {
                                "merge-send"
                            } else {
                                "merge-preview"
                            },
                            revision,
                        ),
                        label,
                        ready,
                    )
                    .px(padding)
                    .aria_keyshortcuts("Control+Enter")
                    .when(!ready, |b| b.opacity(0.55).cursor_default())
                    .on_click(cx.listener(move |this, e: &gpui::ClickEvent, w, cx| {
                        if ready && revision == this.intent && (!review || e.click_count() <= 1) {
                            this.request_merge(review, w, cx);
                        }
                    })),
            )
    }

    pub(in crate::clipboard) fn merge_document(
        &self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let m = self.merge.as_ref()?;
        if let Some(view) = m.comparison.as_ref() {
            return Some(self.compare_view(m, view, w, cx));
        }
        let proof = m.proof.as_ref()?;
        if !proof.shown.get() {
            // An old key release or a double-click on Preview must not accept
            // a new page before that particular review has had a frame.
            let shown = Rc::downgrade(&proof.shown);
            w.on_next_frame(move |_, _| {
                if let Some(ready) = shown.upgrade() {
                    ready.set(true);
                }
            });
        }
        let p = self.nav.palette;
        let revision = self.intent;
        let doc = &proof.document;
        let page = proof.page;
        let pages = doc.pages.len();
        let text = doc.text[doc.pages[page].clone()]
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        let sep = tr(m.order.sep.label());
        let bytes = doc.text.len();
        let summary = tr_format!(
            "{sep} · 共 {bytes} 字节 · 不自动粘贴",
            "{sep} · {bytes} bytes · No automatic paste",
            "{sep} · 共 {bytes} 位元組 · 不自動貼上"
        );
        let sources = m
            .order
            .choices
            .iter()
            .enumerate()
            .map(|(n, c)| {
                let app = c.source.as_deref().unwrap_or_else(|| tr("来源未知"));
                format!("{}. {app}", n + 1)
            })
            .collect::<Vec<_>>()
            .join("    ");
        let pager = div()
            .flex()
            .flex_none()
            .h(px(42.))
            .items_center()
            .justify_center()
            .gap(px(12.))
            .child(
                self.nav
                    .button(Stop::MergeLine, ("merge-prev", revision), "上一页", false)
                    .when(page == 0, |b| b.opacity(0.45).cursor_default())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.intent == revision {
                            this.merge_page(-1, cx)
                        }
                    })),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(p.muted)
                    .child(format!("{} / {pages}", page + 1)),
            )
            .child(
                self.nav
                    .button(Stop::MergeBlank, ("merge-next", revision), "下一页", false)
                    .when(page + 1 == pages, |b| b.opacity(0.45).cursor_default())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.intent == revision {
                            this.merge_page(1, cx)
                        }
                    })),
            );
        let body = panel_chrome::body(p)
            .id("merge-document")
            .track_focus(self.nav.handle(Stop::History))
            .focus_visible(move |s| s.border_color(p.accent))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, w, cx| {
                    w.prevent_default();
                    w.focus(this.nav.handle(Stop::History), cx);
                }),
            )
            .child(
                div()
                    .id(("merge-text", page))
                    .size_full()
                    .p(px(14.))
                    .overflow_y_scroll()
                    .track_scroll(&self.nav.scroll)
                    .child(
                        div()
                            .w_full()
                            .whitespace_normal()
                            .text_color(p.muted)
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .child(sources),
                    )
                    .child(div().h(px(1.)).my(px(10.)).bg(p.line))
                    .child(
                        div()
                            .w_full()
                            .whitespace_normal()
                            .text_size(px(13.))
                            .line_height(px(21.))
                            .child(text),
                    ),
            );
        Some(
            div()
                .id("clipboard-merge-review")
                .role(Role::Application)
                .aria_label(tr("复核合并"))
                .key_context("ClipboardPanel")
                .capture_key_down(cx.listener(Self::shortcut))
                .on_action(cx.listener(|this, _: &Older, w, cx| this.move_from_key(1, w, cx)))
                .on_action(cx.listener(|this, _: &Newer, w, cx| this.move_from_key(-1, w, cx)))
                .size_full()
                .bg(p.background)
                .text_color(p.text)
                .font_family("Segoe UI Variable Text")
                .flex()
                .flex_col()
                .child(self.merge_title(m, cx))
                .child(panel_chrome::status(p, "merge-summary", p.accent, summary))
                .child(body)
                .when(pages > 1, |v| v.child(pager))
                .child(
                    div()
                        .flex_none()
                        .px(px(14.))
                        .py(px(6.))
                        .text_size(px(11.))
                        .text_color(p.muted)
                        .child(tr("复制全部页面，向 Windows 请求跳过历史和同步")),
                )
                .child(self.merge_footer(w, cx)),
        )
    }
}
