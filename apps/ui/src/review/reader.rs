//! Stable header and paragraph actions keep text positions unchanged when
//! hover, selection or picture scrolling changes the active paragraph.
use super::*;
use gpui::{FontWeight, MouseButton};

#[derive(Default, PartialEq, Debug)]
struct Totals {
    translated: usize,
    missing: usize,
    skipped: usize,
    busy: usize,
}

fn totals(items: &[Row]) -> Totals {
    let mut totals = Totals::default();
    for row in items {
        if row.skipped {
            totals.skipped += 1;
            continue;
        }
        if row.missing() {
            totals.missing += 1;
        } else {
            totals.translated += 1;
        }
        if row.busy {
            totals.busy += 1;
        }
    }
    totals
}

fn button(
    owner: &WeakEntity<Review>,
    id: usize,
    label: &'static str,
    op: Op,
    primary: bool,
    enabled: bool,
) -> gpui::Stateful<gpui::Div> {
    let owner = owner.clone();
    home::action_button((label, id), tr(label).into(), primary, enabled)
        .h(px(26.))
        .px(px(7.))
        .flex_none()
        .rounded(home::general::edge(5.))
        .when(enabled, |v| {
            v.on_click(move |_, w, cx| {
                let _ = owner.update(cx, |this, cx| this.act(id, op, w, cx));
            })
        })
}

fn is_link(row: &Row) -> bool {
    let source = row
        .source
        .trim_start_matches(|c: char| c.is_whitespace() || "•●◦▪*-".contains(c));
    matches!(row.kind.as_str(), "link" | "list-link")
        || ["https://", "http://", "www."].iter().any(|prefix| {
            source
                .get(..prefix.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
        })
}

impl Review {
    fn header(&self, owner: &WeakEntity<Self>, palette: Palette, compact: bool) -> gpui::Div {
        let id = self.active;
        let copy = div()
            .flex()
            .flex_wrap()
            .gap(px(5.))
            .items_center()
            .child(
                div()
                    .mr(px(3.))
                    .text_size(px(13.))
                    .text_color(palette.muted)
                    .child(tr("复制全文")),
            )
            .child(
                button(
                    owner,
                    id,
                    "译文",
                    Op::Copy(CopyMode::Translation),
                    true,
                    true,
                )
                .aria_label(tr("全部译文")),
            )
            .child(
                button(owner, id, "原文", Op::Copy(CopyMode::Source), false, true)
                    .aria_label(tr("全部原文")),
            )
            .child(
                button(owner, id, "双语", Op::Copy(CopyMode::Both), false, true)
                    .aria_label(tr("复制双语")),
            );
        let size = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                button(owner, id, "A−", Op::Font(-1), false, self.font > 14)
                    .aria_label(tr("减小译文字号")),
            )
            .child(self.font.to_string())
            .child(
                button(owner, id, "A+", Op::Font(1), false, self.font < 26)
                    .aria_label(tr("增大译文字号")),
            );
        let tools = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(6.))
            .child(button(
                owner,
                id,
                if self.source {
                    "收起原文"
                } else {
                    "展开原文"
                },
                Op::ToggleSource,
                false,
                true,
            ))
            .child(size);
        div()
            .flex_none()
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .px(px(12.))
            .py(px(6.))
            .bg(palette.surface)
            .border_b_1()
            .border_color(palette.line)
            .justify_between()
            .child(copy)
            .child(tools)
            .when(compact, |v| v.child(self.progress(owner, palette)))
    }

    pub(super) fn progress(&self, owner: &WeakEntity<Self>, palette: Palette) -> gpui::Div {
        let id = self.active;
        let count = totals(&self.items);
        let flagged = self
            .items
            .iter()
            .filter(|row| self.checks.flagged(row))
            .count();
        let all = self.items.len() - count.skipped;
        let (done, lost) = (count.translated, count.missing);
        let summary = tr_format!(
            "已译 {done}/{all} 段",
            "{done}/{all} translated",
            "已譯 {done}/{all} 段"
        );
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .text_size(px(13.))
            .text_color(palette.muted)
            .when(all > 0, |v| v.child(summary))
            .when(flagged > 0 && self.edit.is_none(), |v| {
                let owner = owner.clone();
                let title = tr_format!(
                    "待复核 {flagged} · 下一处",
                    "Review {flagged} · Next",
                    "待複核 {flagged} · 下一處"
                );
                v.child(
                    div()
                        .id("review-next-audit")
                        .debug_selector(|| "review-next-audit".into())
                        .role(Role::Button)
                        .aria_label(title.clone())
                        .tab_index(0)
                        .text_color(palette.danger)
                        .underline()
                        .cursor_pointer()
                        .child(title)
                        .on_click(move |_, w, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                this.act(this.active, Op::NextAudit, w, cx);
                            });
                        }),
                )
            })
            .when(count.skipped > 0 && count.busy == 0, |v| {
                let n = count.skipped;
                v.child(tr_format!("已跳过 {n} 段", "{n} skipped", "已跳過 {n} 段"))
            })
            .when(count.busy == 0 && lost > 0, |v| {
                let owner = owner.clone();
                v.child(
                    div()
                        .id("review-next-missing")
                        .role(Role::Button)
                        .aria_label(tr("定位下一处缺译"))
                        .text_color(palette.danger)
                        .underline()
                        .cursor_pointer()
                        .child(tr_format!("缺译 {lost}", "{lost} missing", "缺譯 {lost}"))
                        .on_click(move |_, w, cx| {
                            let _ =
                                owner.update(cx, |this, cx| this.act(id, Op::NextMissing, w, cx));
                        }),
                )
            })
            .when(count.busy > 0, |v| {
                let n = count.busy;
                v.child(tr_format!(
                    "翻译中 {n} 段",
                    "Translating {n}",
                    "翻譯中 {n} 段"
                ))
            })
            .when(count.busy == 0 && lost > 0, |v| {
                v.child(
                    button(
                        owner,
                        id,
                        "补译",
                        Op::RetryMissing,
                        false,
                        !self.batch.pending && self.batch.count() == 0,
                    )
                    .aria_label(tr("补译缺失段落")),
                )
            })
    }

    fn footer(&self, owner: &WeakEntity<Self>, palette: Palette) -> gpui::Div {
        let mut bar = div()
            .flex_none()
            .flex()
            .flex_col()
            .px(px(10.))
            .py(px(7.))
            .gap(px(5.))
            .bg(palette.panel)
            .border_t_1()
            .border_color(palette.divider);
        if !self.status.is_empty() {
            bar = bar.child(
                div()
                    .id("review-status")
                    .max_h(px(40.))
                    .overflow_y_scroll()
                    .text_size(px(13.))
                    .text_color(palette.muted)
                    .child(platform_win::locale::tr_error(&self.status)),
            );
        }
        let group = div().flex().flex_wrap().items_center().gap(px(5.));
        if let Some(edit) = &self.edit {
            let id = edit.id;
            return bar
                .child(
                    div()
                        .w_full()
                        .border_1()
                        .border_color(palette.outline)
                        .rounded(palette.radius.min(px(5.)))
                        .overflow_hidden()
                        .child(edit.input.clone()),
                )
                .child(
                    group
                        .child(button(owner, id, "保存修改", Op::Save, true, !edit.saving))
                        .child(button(
                            owner,
                            id,
                            "取消修改",
                            Op::Cancel,
                            false,
                            !edit.saving,
                        )),
                );
        }
        let id = self.active;
        let Some(item) = self.items.iter().find(|p| p.id == id) else {
            return bar;
        };
        let enabled = !self.batch.locked(&self.items);
        let n = self.batch.count();
        if n > 0 {
            let skipped = self
                .items
                .iter()
                .filter(|r| r.skipped && self.batch.contains(r.id))
                .count();
            return bar.child(
                group
                    .text_size(px(13.))
                    .text_color(palette.muted)
                    .child(tr_format!("已选 {n} 段", "{n} selected", "已選 {n} 段"))
                    .child(button(
                        owner,
                        id,
                        "不译",
                        Op::SetSkipped(true),
                        n > skipped,
                        enabled && n > skipped,
                    ))
                    .when(skipped > 0, |v| {
                        v.child(button(
                            owner,
                            id,
                            "恢复翻译",
                            Op::SetSkipped(false),
                            n == skipped,
                            enabled,
                        ))
                    })
                    .child(button(
                        owner,
                        id,
                        "取消选择",
                        Op::ClearChecks,
                        false,
                        !self.batch.pending,
                    )),
            );
        }
        let group = group.when(batch::visible(&self.items), |v| {
            v.child(button(
                owner,
                id,
                "不译",
                Op::SetSkipped(true),
                false,
                false,
            ))
        });
        if item.skipped {
            return bar.child(
                group
                    .child(button(owner, id, "复制本段原文", Op::Source, false, true))
                    .child(button(owner, id, "恢复翻译", Op::Resume, false, enabled)),
            );
        }
        bar.child(
            group
                .child(button(
                    owner,
                    id,
                    "复制本段译文",
                    Op::Translation,
                    false,
                    !item.missing(),
                ))
                .child(button(owner, id, "复制本段原文", Op::Source, false, true))
                .child(button(owner, id, "编辑", Op::Edit, false, enabled))
                .child(button(owner, id, "重译", Op::Retry, false, enabled))
                .when(item.restorable, |v| {
                    v.child(button(
                        owner,
                        id,
                        "恢复手改译文",
                        Op::Restore,
                        false,
                        enabled,
                    ))
                }),
        )
    }

    // A separate hit target outside the paragraph prevents a check from
    // changing the active row, clearing text selection or moving the picture.
    fn checkbox(
        &self,
        i: usize,
        owner: &WeakEntity<Self>,
        p: Palette,
        enabled: bool,
    ) -> gpui::Stateful<gpui::Div> {
        let id = self.items[i].id;
        let checked = self.batch.contains(id);
        let owner = owner.clone();
        let n = i + 1;
        div()
            .id(("review-check", id))
            .role(Role::CheckBox)
            .aria_label(tr_format!(
                "勾选第 {n} 段",
                "Select paragraph {n}",
                "勾選第 {n} 段"
            ))
            .aria_toggled(checked.into())
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .mt(px(6.))
            .w(px(28.))
            .h(px(28.))
            .rounded(p.radius.min(px(5.)))
            .when(enabled, |v| {
                v.cursor_pointer()
                    .tab_index(0)
                    .hover(move |v| v.bg(p.hover))
                    .on_click(move |_, w, cx| {
                        let _ = owner.update(cx, |this, cx| this.act(id, Op::Check, w, cx));
                    })
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(17.))
                    .rounded(p.radius.min(px(4.)))
                    .border_1()
                    .border_color(if checked {
                        p.primary
                    } else if enabled {
                        p.muted
                    } else {
                        p.outline
                    })
                    .bg(if checked { p.primary } else { p.surface })
                    .text_color(p.on_primary)
                    .text_size(px(13.))
                    .line_height(px(15.))
                    .when(checked, |v| v.child("✓")),
            )
    }

    fn paragraph(
        &self,
        i: usize,
        owner: &WeakEntity<Self>,
        p: Palette,
        checks: Option<bool>,
    ) -> AnyElement {
        let Some(row) = self.items.get(i) else {
            return div().into_any_element();
        };
        let id = row.id;
        let active = self.edit.as_ref().map_or(self.active, |edit| edit.id) == id;
        let link = is_link(row);
        let missing = row.missing();
        let font = self.font as f32;
        let size = match row.kind.as_str() {
            "heading" => font + 4.,
            "caption" => (font - 1.).max(14.),
            _ => font,
        };
        let title = row.kind == "heading";
        let show_source = !row.skipped && (self.source || missing);
        let source_color = if active { p.on_soft } else { p.muted };
        let color = if active {
            p.on_soft
        } else if missing {
            p.danger
        } else if link {
            p.accent
        } else if row.kind == "caption" {
            p.muted
        } else {
            p.text
        };
        let mut body = div().flex().flex_col().gap(px(5.)).min_w_0().flex_1();
        if show_source {
            body = body.child(
                div()
                    .w_full()
                    .text_color(source_color)
                    .text_size(px(14.))
                    .line_height(px(21.))
                    .child(row.source.clone()),
            );
        }
        body = body.child(
            self.selection
                .body(i, row, owner)
                .text_size(px(size))
                .line_height(px(size * if title { 1.45 } else { 1.65 }))
                .text_color(color)
                .when(title, |v| v.font_weight(FontWeight::SEMIBOLD))
                .when(link && !missing, |v| v.underline()),
        );
        if row.skipped || row.edited || row.busy {
            body = body.child(div().text_size(px(12.)).text_color(source_color).child(tr(
                if row.skipped {
                    "已跳过"
                } else if row.busy {
                    "正在翻译…"
                } else {
                    "已编辑"
                },
            )));
        }
        if let Some(hint) = self.checks.hint(row) {
            let flagged = self.checks.flagged(row);
            body = body.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .w_full()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .when(flagged && active, |v| {
                        v.bg(p.surface).rounded(p.radius.min(px(4.))).px_1()
                    })
                    .text_color(if flagged { p.danger } else { source_color })
                    .child(div().min_w_0().child(hint))
                    .when(flagged && self.edit.is_none(), |v| {
                        let owner = owner.clone();
                        let press = owner.clone();
                        let dismiss = platform_win::locale::pick("忽略本次", "Dismiss", "忽略本次");
                        v.child(
                            div()
                                .id(("ignore-audit", id))
                                .debug_selector(move || format!("ignore-audit-{id}"))
                                .role(Role::Button)
                                .aria_label(tr_format!(
                                    "忽略本次 · 第 {} 段",
                                    "Dismiss · paragraph {}",
                                    "忽略本次 · 第 {} 段",
                                    i + 1
                                ))
                                .tab_index(0)
                                .text_color(p.accent)
                                .underline()
                                .cursor_pointer()
                                .child(dismiss)
                                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                    let _ = press.update(cx, |this, _| this.checks.press(id));
                                    cx.stop_propagation();
                                })
                                .on_click(move |event, w, cx| {
                                    let _ = owner.update(cx, |this, cx| {
                                        if this.checks.release(id)
                                            || matches!(event, gpui::ClickEvent::Keyboard(_))
                                        {
                                            this.act(id, Op::IgnoreAudit, w, cx);
                                        }
                                    });
                                }),
                        )
                    }),
            );
        }
        let display = if row.skipped {
            &row.source
        } else {
            &row.translation
        };
        let marker = matches!(row.kind.as_str(), "list" | "list-link")
            && !display
                .trim_start()
                .starts_with(['•', '●', '▪', '◦', '*', '-', '–', '—'])
            && !display.starts_with(|c: char| c.is_ascii_digit());
        let weak = owner.clone();
        let paragraph = div()
            .id(("paragraph", id))
            .aria_label(tr_format!(
                "查看第 {} 段",
                "Show paragraph {}",
                "檢視第 {} 段",
                i + 1
            ))
            .cursor_pointer()
            .flex()
            .flex_1()
            .min_w_0()
            .items_start()
            .py(px(7.))
            .px(px(10.))
            .border_l(px(3.))
            .rounded(p.radius.min(px(4.)))
            .border_color(if active {
                p.accent
            } else {
                gpui::transparent_black().into()
            })
            .when(active, |v| v.bg(p.soft))
            .when(!active, |v| v.hover(move |v| v.bg(p.hover)))
            .when(marker, |v| {
                v.child(
                    div()
                        .w(px(17.))
                        .flex_none()
                        .text_color(color)
                        .text_size(px(size))
                        .line_height(px(size * 1.65))
                        .child("•"),
                )
            })
            .child(body)
            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.selection.clear();
                    this.focus_row(id, w, cx);
                });
            });
        div()
            .w_full()
            .flex()
            .items_start()
            .px(px(8.))
            .py(px(2.))
            .when_some(checks, |v, enabled| {
                v.child(self.checkbox(i, owner, p, enabled))
            })
            .child(paragraph)
            .into_any_element()
    }

    pub(super) fn text_panel(
        &mut self,
        p: Palette,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        self.selection.new_frame();
        let weak = cx.entity().downgrade();
        let owner = weak.clone();
        let checks = batch::visible(&self.items)
            .then(|| self.edit.is_none() && !self.batch.locked(&self.items));
        let rows = list(self.list.clone(), move |i, _, cx| {
            let Some(view) = owner.upgrade() else {
                return div().into_any_element();
            };
            view.read(cx).paragraph(i, &owner, p, checks)
        })
        .size_full();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.surface)
            .when(self.edit.is_none(), |root| {
                root.child(self.header(&weak, p, compact))
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .py(px(6.))
                    .child(rows)
                    .on_mouse_move(cx.listener(Self::drag))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release)),
            )
            .child(self.footer(&weak, p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::tests::sample;
    #[test]
    fn excluded_rows_leave_progress_on_only_the_requested_work() {
        let mut rows = vec![
            sample(5, "title", "标题"),
            sample(7, "link", ""),
            sample(2, "body", ""),
            sample(6, "footer", ""),
        ];
        rows[0].skipped = true;
        rows[1].skipped = true;
        rows[2].busy = true;
        rows[3].busy = true;
        assert_eq!(
            totals(&rows),
            Totals {
                translated: 0,
                missing: 2,
                skipped: 2,
                busy: 2
            }
        );
        rows[2].busy = false;
        rows[2].translation = "正文".into();
        assert_eq!(
            totals(&rows),
            Totals {
                translated: 1,
                missing: 1,
                skipped: 2,
                busy: 1
            }
        );
        rows[3].busy = false;
        assert_eq!(
            totals(&rows),
            Totals {
                translated: 1,
                missing: 1,
                skipped: 2,
                busy: 0
            }
        );
    }
    #[test]
    fn retrying_a_good_row_still_counts_as_translated() {
        let mut items = vec![
            sample(2, "text", "正文"),
            sample(9, "heading", ""),
            sample(1, "url", ""),
        ];
        items[0].busy = true;
        items[1].busy = true;
        assert_eq!(
            totals(&items),
            Totals {
                translated: 1,
                missing: 2,
                skipped: 0,
                busy: 2
            }
        );
    }
    #[test]
    fn style_only_links_with_evidence() {
        assert!(is_link(&sample(0, "• HTTPS://example.org", "网址")));
        assert!(!is_link(&sample(2, "• a plain item", "普通条目")));
        let mut link = sample(5, "• a colored item", "有色条目");
        link.kind = "list-link".into();
        assert!(is_link(&link));
    }
}
