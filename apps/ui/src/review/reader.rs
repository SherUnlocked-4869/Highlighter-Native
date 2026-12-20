//! Stable header and paragraph actions keep text positions unchanged when
//! hover, selection or a remote scroll changes the active paragraph.
use super::*;
use gpui::{FontWeight, MouseButton};

#[derive(Default, PartialEq, Debug)]
struct Totals {
    translated: usize,
    missing: usize,
    busy: usize,
}

fn totals(items: &[Row]) -> Totals {
    let mut totals = Totals::default();
    for row in items {
        if row.translation.is_empty() {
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
        .rounded(px(5.))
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
    fn header(&self, owner: &WeakEntity<Self>, palette: Palette) -> gpui::Div {
        let id = self.active;
        let (count, all) = (totals(&self.items), self.items.len());
        let (done, lost) = (count.translated, count.missing);
        let summary = tr_format!(
            "已译 {done}/{all} 段",
            "{done}/{all} translated",
            "已譯 {done}/{all} 段"
        );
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
        let summary = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .text_size(px(13.))
            .text_color(palette.muted)
            .child(summary)
            .when(lost > 0, |v| {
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
            .when(count.busy > 0, |v| v.child(tr("正在翻译…")))
            .when(count.busy == 0 && lost > 0, |v| {
                v.child(
                    button(owner, id, "补译", Op::RetryMissing, false, true)
                        .aria_label(tr("补译缺失段落")),
                )
            });
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(6.))
            .px(px(12.))
            .py(px(9.))
            .bg(palette.panel)
            .border_b_1()
            .border_color(palette.divider)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .justify_between()
                    .child(copy)
                    .child(tools),
            )
            .child(summary)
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
                        .rounded(px(5.))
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
        bar.child(
            group
                .child(button(
                    owner,
                    id,
                    "复制本段译文",
                    Op::Translation,
                    false,
                    !item.translation.is_empty(),
                ))
                .child(button(owner, id, "复制本段原文", Op::Source, false, true))
                .child(button(owner, id, "编辑", Op::Edit, false, !item.busy))
                .child(button(owner, id, "重译", Op::Retry, false, !item.busy))
                .when(item.restorable, |v| {
                    v.child(button(
                        owner,
                        id,
                        "恢复手改译文",
                        Op::Restore,
                        false,
                        !item.busy,
                    ))
                }),
        )
    }

    fn paragraph(&self, i: usize, owner: &WeakEntity<Self>, p: Palette) -> AnyElement {
        let Some(row) = self.items.get(i) else {
            return div().into_any_element();
        };
        let id = row.id;
        let active = self.edit.as_ref().map_or(self.active, |edit| edit.id) == id;
        let link = is_link(row);
        let missing = row.translation.is_empty();
        let font = self.font as f32;
        let size = match row.kind.as_str() {
            "heading" => font + 4.,
            "caption" => (font - 1.).max(14.),
            _ => font,
        };
        let title = row.kind == "heading";
        let show_source = self.source || missing;
        let source_color = if active { p.on_soft } else { p.muted };
        let color = if missing {
            p.danger
        } else if link {
            p.accent
        } else if active {
            p.on_soft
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
        if row.edited || row.busy {
            body = body.child(div().text_size(px(12.)).text_color(source_color).child(tr(
                if row.busy {
                    "正在翻译…"
                } else {
                    "已编辑"
                },
            )));
        }
        let marker = matches!(row.kind.as_str(), "list" | "list-link")
            && !row
                .translation
                .trim_start()
                .starts_with(['•', '●', '▪', '◦', '*', '-', '–', '—'])
            && !row.translation.starts_with(|c: char| c.is_ascii_digit());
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
            .w_full()
            .items_start()
            .py(px(7.))
            .px(px(10.))
            .border_l(px(3.))
            .rounded(px(4.))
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
            .px(px(8.))
            .py(px(2.))
            .child(paragraph)
            .into_any_element()
    }
}

impl Render for Review {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::current(w);
        self.selection.new_frame();
        let weak = cx.entity().downgrade();
        let owner = weak.clone();
        let rows = list(self.list.clone(), move |i, _, cx| {
            let Some(view) = owner.upgrade() else {
                return div().into_any_element();
            };
            view.read(cx).paragraph(i, &owner, p)
        })
        .size_full();
        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .font_family("Segoe UI Variable Text")
            .text_size(px(14.))
            .text_color(p.text)
            .bg(p.surface)
            .when(self.edit.is_none(), |root| {
                root.child(self.header(&weak, p))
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
