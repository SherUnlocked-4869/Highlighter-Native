use super::*;
use crate::panel_chrome;
use diff::{Comparison, Fragment};
use gpui::{HighlightStyle, ScrollHandle, StyledText};
use platform_win::locale::pick;

#[derive(Clone, Copy)]
pub(super) enum Command {
    Step(isize),
    Spaces,
    Swap,
}

impl Panel {
    pub(super) fn request_comparison(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.parked || self.publishing || !self.search_ready(cx) || !w.is_window_active() {
            return;
        }
        if self.session && self.history.expire() {
            self.refresh(self.selected, cx);
        }
        let Some(mode) = self
            .merge
            .as_ref()
            .filter(|m| !m.reviewing() && m.work.is_none())
        else {
            return;
        };
        let pair = mode
            .same_policy()
            .and_then(|()| mode.order.pair(&self.history, &mode.policy));
        let request = match pair {
            Ok(r) => r,
            Err(e) => return self.merge_error(e, cx),
        };
        self.invalidate_intent();
        w.focus(self.nav.handle(Stop::History), cx);
        let Some(mode) = &mut self.merge else { return };
        let stop = Arc::new(AtomicBool::new(false));
        mode.work = Some(Work(stop.clone()));
        mode.error = None;
        cx.notify();
        // This branch intentionally owns no clipboard sequence, target or
        // prepared data. Replacing the system clipboard cannot publish a diff.
        cx.spawn_in(w, async move |this, cx| {
            let cancel = stop.clone();
            let result = cx
                .background_spawn(
                    async move { Comparison::new(request.read_pair(&cancel)?, &cancel) },
                )
                .await;
            if stop.load(Ordering::Acquire) {
                return;
            }
            let _ = this.update_in(cx, |this, w, cx| {
                if this.session && this.history.expire() {
                    this.refresh(this.selected, cx);
                }
                let ready = !this.parked
                    && !this.publishing
                    && this.search_ready(cx)
                    && w.is_window_active()
                    && this.nav.handle(Stop::History).is_focused(w);
                let Some(m) = this.merge.as_mut().filter(|m| {
                    m.work
                        .as_ref()
                        .is_some_and(|job| Arc::ptr_eq(&job.0, &stop))
                }) else {
                    return;
                };
                m.work = None;
                if !ready || m.reviewing() {
                    return this.merge_error(STALE, cx);
                }
                match m
                    .same_policy()
                    .and_then(|()| m.order.verify(&this.history, &m.policy))
                    .and(result)
                {
                    Ok(view) => {
                        m.comparison = Some(view);
                        this.nav.scroll = ScrollHandle::new();
                        this.invalidate_intent();
                        cx.notify();
                    }
                    Err(reason) => this.merge_error(reason, cx),
                }
            });
        })
        .detach();
    }

    pub(super) fn move_compare(&mut self, command: Command, cx: &mut Context<Self>) {
        let Some(m) = self.merge.as_mut() else { return };
        if let Err(e) = m
            .same_policy()
            .and_then(|()| m.order.verify(&self.history, &m.policy))
        {
            return self.merge_error(e, cx);
        }
        let Some(view) = &mut m.comparison else {
            return;
        };
        let delta = match command {
            Command::Step(n) => n,
            Command::Spaces => {
                view.visible = !view.visible;
                0
            }
            Command::Swap => {
                view.swapped = !view.swapped;
                0
            }
        };
        view.step(delta);
        self.nav.scroll = ScrollHandle::new();
        self.invalidate_intent();
        cx.notify();
    }

    pub(super) fn compare_view(
        &self,
        m: &Mode,
        view: &Comparison,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.nav.palette;
        let revision = self.intent;
        let n = view.count();
        let pos = view.current + 1;
        let pair = view.page();
        let kind = match pair {
            Some([left, _]) if left.line.is_none() => pick("新增一行", "Line added", "新增一行"),
            Some([_, right]) if right.line.is_none() => {
                pick("删除一行", "Line removed", "刪除一行")
            }
            _ => pick("行内变化", "Line changed", "行內變化"),
        };
        let status = if n == 0 {
            pick(
                "两条原文完全一致",
                "Both original texts are identical",
                "兩段原文完全相同",
            )
            .to_owned()
        } else if view.by_position {
            tr_format!(
                "{kind} · {pos}/{n} · 未自动对齐",
                "{kind} · {pos}/{n} · Not aligned",
                "{kind} · {pos}/{n} · 未自動對齊"
            )
        } else {
            tr_format!(
                "{kind} · {pos}/{n} · 只读",
                "{kind} · {pos}/{n} · Read only",
                "{kind} · {pos}/{n} · 唯讀"
            )
        };
        let wide = window_frame::breakpoint_width(w) >= px(620.);
        let mut content = div()
            .flex()
            .gap(px(10.))
            .w_full()
            .when(!wide, |d| d.flex_col());
        for i in 0..2 {
            let before = i == 0;
            let record = if view.swapped { 1 - i } else { i };
            let name = m.order.choices[record]
                .source
                .as_deref()
                .unwrap_or_else(|| tr("来源未知"));
            let label = if record == 0 { "A" } else { "B" };
            let part = pair.map(|pair| &pair[i]);
            let header = match part.and_then(|v| v.line) {
                Some(line) => tr_format!(
                    "{label} · 第 {line} 行 · {name}",
                    "{label} · Line {line} · {name}",
                    "{label} · 第 {line} 行 · {name}"
                ),
                None => format!("{label} · {name}"),
            };
            let mut cell = div()
                .min_w_0()
                .rounded(p.radius)
                .p(px(10.))
                .bg(p.panel)
                .when(wide, |d| d.flex_1())
                .when(!wide, |d| d.w_full())
                .child(
                    div()
                        .text_color(p.muted)
                        .text_size(px(12.))
                        .text_ellipsis()
                        .child(header),
                );
            #[cfg(all(test, todo_view_tests))]
            {
                cell = cell
                    .debug_selector(move || if before { "diff-left" } else { "diff-right" }.into());
            }
            if let Some(part) = part {
                cell = cell.child(compare_text(p, part, before));
            }
            content = content.child(cell);
        }
        let mut actions = div()
            .flex()
            .flex_wrap()
            .flex_none()
            .gap(px(5.))
            .px(px(12.))
            .py(px(6.));
        for (stop, name, title, op) in [
            (
                Stop::MergeLine,
                "diff-prev",
                pick("上一处", "Previous", "上一處"),
                Command::Step(-1),
            ),
            (
                Stop::MergeBlank,
                "diff-next",
                pick("下一处", "Next", "下一處"),
                Command::Step(1),
            ),
            (
                Stop::MergeSpace,
                "diff-swap",
                pick("交换", "Swap", "交換"),
                Command::Swap,
            ),
            (
                Stop::MergeComma,
                "diff-spaces",
                pick("显示空白", "Show spaces", "顯示空白"),
                Command::Spaces,
            ),
        ] {
            if n == 0 || (n == 1 && matches!(op, Command::Step(_))) {
                continue;
            }
            actions = actions.child(
                self.nav
                    .button(
                        stop,
                        (name, revision),
                        title,
                        matches!(op, Command::Spaces) && view.visible,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.intent == revision {
                            this.move_compare(op, cx);
                        }
                    })),
            );
        }
        actions = actions.child(
            self.nav
                .button(Stop::MergeBack, ("diff-back", revision), "继续选择", false)
                .on_click(cx.listener(move |this, _, w, cx| {
                    if this.intent == revision {
                        this.return_to_order(w, cx);
                    }
                })),
        );
        let body = panel_chrome::body(p)
            .id("diff-document")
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
                    .id(("diff-text", revision))
                    .size_full()
                    .p(px(12.))
                    .overflow_y_scroll()
                    .track_scroll(&self.nav.scroll)
                    .child(content)
                    .when(
                        pair.is_some_and(|pair| pair.iter().any(|row| row.clipped)),
                        |d| {
                            d.child(
                                div()
                                    .text_color(p.muted)
                                    .text_size(px(11.))
                                    .mt(px(8.))
                                    .child(pick(
                                        "长行只展示差异起点附近的内容。",
                                        "Long lines show the start of the change.",
                                        "長行只顯示差異起點附近的內容。",
                                    )),
                            )
                        },
                    )
                    .when(n != 0 && view.visible, |d| {
                        d.child(
                            div()
                                .text_color(p.muted)
                                .text_size(px(11.))
                                .mt(px(8.))
                                .child(pick(
                                    "· 空格   ⇥ 制表符   ∅ 空缺   ⟨LF⟩ 换行",
                                    "· Space   ⇥ Tab   ∅ Gap   ⟨LF⟩ Line break",
                                    "· 空格   ⇥ 定位字元   ∅ 空缺   ⟨LF⟩ 換行",
                                )),
                        )
                    }),
            );
        div()
            .id("clipboard-compare")
            .role(Role::Application)
            .aria_label(pick("比较文本", "Compare text", "比較文字"))
            .key_context("ClipboardPanel")
            .capture_key_down(cx.listener(Self::shortcut))
            .on_action(cx.listener(|this, _: &Older, w, cx| this.move_from_key(1, w, cx)))
            .on_action(cx.listener(|this, _: &Newer, w, cx| this.move_from_key(-1, w, cx)))
            .size_full()
            .bg(p.background)
            .text_color(p.text)
            .flex()
            .flex_col()
            .child(self.merge_title(m, cx))
            .child(panel_chrome::status(p, "diff-summary", p.accent, status))
            .child(body)
            .child(actions)
    }
}

fn compare_text(p: Palette, fragment: &Fragment, before: bool) -> Div {
    let ink = if before { p.danger } else { p.positive };
    let body = div()
        .flex()
        .items_start()
        .gap(px(6.))
        .mt(px(5.))
        .text_size(px(13.))
        .line_height(px(21.));
    if fragment.line.is_none() {
        return body.text_color(p.muted).child(pick(
            "此侧无对应行",
            "No corresponding line",
            "此側無對應行",
        ));
    }
    let mut value = StyledText::new(fragment.text.clone());
    if !fragment.mark.is_empty() {
        value = value.with_highlights([(
            fragment.mark.clone(),
            HighlightStyle {
                background_color: Some(ink.opacity(0.15).into()),
                color: Some(ink.into()),
                ..Default::default()
            },
        )]);
    }
    body.child(
        div()
            .flex_none()
            .text_color(ink)
            .child(if before { "−" } else { "+" }),
    )
    .child(div().flex_1().min_w_0().whitespace_normal().child(value))
}
