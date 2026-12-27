use super::check::{Collision, Problem, Row};
use super::*;
use crate::local_search::shelf::button;
use gpui::Stateful;

fn reason(problem: Problem) -> &'static str {
    tr(match problem {
        Problem::Empty => "名称不能为空",
        Problem::Separator => "名称不能包含路径分隔符",
        Problem::Forbidden => "含控制字符或禁用字符",
        Problem::Trailing => "末尾有空格或句点",
        Problem::Reserved => "保留设备名",
        Problem::AppDevice => "待办导入不支持此设备名",
        Problem::AppControl => "待办导入不支持此控制字符",
        Problem::Uncertain => "名称含替换字符，无法可靠核对",
    })
}

fn findings(row: &Row, index: usize, destination: Destination) -> String {
    let mut parts: Vec<_> = row
        .problems
        .iter()
        .copied()
        .map(|p| reason(p).to_owned())
        .collect();
    if row.next(index, Collision::Unknown).is_some() {
        parts.push(tr("部分名称无法比较").into());
    }
    if let Some(units) = destination.units(row) {
        let count = platform_win::tr_format!(
            "{units} 个 UTF-16 单元（含结尾空字符）",
            "{units} UTF-16 units including NUL",
            "{units} 個 UTF-16 單元（含結尾空字元）"
        );
        parts.push(count);
        if units > 260 {
            parts.push(tr("超过传统 260 限制，部分程序可能不支持").into());
        }
    }
    parts.join(" · ")
}

fn row_view(
    row: &Row,
    i: usize,
    review: &Review,
    p: Palette,
    cx: &mut Context<Search>,
) -> Stateful<Div> {
    let selected = i == review.active;
    let id = review.trial.entity_id();
    let name = row.original.clone();
    let title = format!("{}{}", row.folder, name);
    let problems = findings(row, i, review.destination);
    let secondary = if selected { p.on_soft } else { p.muted };
    let trial = row.trial.clone();
    let hint = format!("{title}\n{}    {trial}\n{problems}", tr("试填名称"));
    let mut view = div()
        .id(("checked-name", i))
        .debug_selector(|| format!("name-row-{i}-{selected}"))
        .role(Role::Button)
        .aria_selected(selected)
        .aria_label(hint.clone())
        .flex()
        .items_center()
        .gap(px(10.))
        .h(px(58.))
        .px(px(10.))
        .border_b_1()
        .border_color(p.line)
        .cursor_pointer()
        .when(selected, |d| {
            d.bg(p.soft).text_color(p.on_soft).border_color(p.accent)
        })
        .when(!selected, |d| d.hover(|d| d.bg(p.hover)))
        .tooltip(move |_, cx| cx.new(|_| SearchHint(hint.clone())).into())
        .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
        .on_click(cx.listener(move |s, e: &gpui::ClickEvent, w, cx| {
            if s.current_review(id, e) {
                s.select_name(i, w, cx);
            }
        }))
        .child(
            div()
                .w(px(24.))
                .flex_none()
                .text_color(secondary)
                .child((i + 1).to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().text_ellipsis().child(name))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(secondary)
                        .text_ellipsis()
                        .child(row.folder.clone()),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().text_ellipsis().child(trial))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_ellipsis()
                        .text_color(secondary)
                        .when(row.warning(review.destination), |d| {
                            d.text_color(p.danger).when(selected, |d| {
                                d.bg(p.surface).rounded(general::edge(4.)).px_1()
                            })
                        })
                        .child(problems),
                ),
        );
    for (kind, key, label) in [
        (Collision::Same, "same-name", tr("完全重名")),
        (Collision::Possible, "similar-name", tr("可能重名")),
    ] {
        if let Some(other) = row.next(i, kind) {
            view = view.child(
                button((key, i), format!("{label} → {}", other + 1), p)
                    .text_color(p.danger)
                    .on_click(cx.listener(move |s, e: &gpui::ClickEvent, w, cx| {
                        cx.stop_propagation();
                        if s.current_review(id, e)
                            && s.names
                                .as_ref()
                                .and_then(|r| r.draft.0.get(i))
                                .and_then(|row| row.next(i, kind))
                                == Some(other)
                        {
                            s.select_name(other, w, cx);
                        }
                    })),
            );
        }
    }
    view
}

impl Search {
    fn current_review(&self, id: gpui::EntityId, event: &gpui::ClickEvent) -> bool {
        event.click_count() <= 1
            && self
                .names
                .as_ref()
                .is_some_and(|r| r.trial.entity_id() == id)
    }

    pub(in crate::local_search) fn render_names(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let review = self.names.as_ref()?;
        let id = review.trial.entity_id();
        let p = self.palette;
        let rows = &review.draft.0;
        let n = rows.len();
        let current = review.active + 1;
        let selected = &rows[review.active];
        let flagged = rows
            .iter()
            .filter(|r| r.warning(review.destination))
            .count();
        let heading = platform_win::tr_format!(
            "检查名称  {current}/{n}",
            "Check names  {current}/{n}",
            "檢查名稱  {current}/{n}"
        );
        let total = platform_win::tr_format!(
            "{flagged} 项需核对",
            "{flagged} to review",
            "{flagged} 項需核對"
        );
        let original = format!("{}  {}", tr("原名"), selected.original);
        let active = if review.too_long {
            tr("试填超过 32767 个 UTF-16 单元，缩短或恢复原名后继续").to_owned()
        } else {
            findings(selected, review.active, review.destination)
        };
        let mut list = div()
            .id("checked-names")
            .overflow_y_scroll()
            .track_scroll(&review.scroll)
            .flex_1()
            .min_h_0()
            .rounded(general::edge(8.))
            .bg(p.surface)
            .border_1()
            .border_color(p.line);
        if !review.too_long {
            for (i, row) in rows.iter().enumerate() {
                list = list.child(row_view(row, i, review, p, cx));
            }
        }
        Some(
            div()
                .id("name-review")
                .size_full()
                .track_focus(&self.focus)
                .flex()
                .flex_col()
                .gap(px(7.))
                .px(px(14.))
                .pb(px(12.))
                .bg(general::backdrop())
                .text_color(p.text)
                .text_size(px(13.))
                .font_family("Segoe UI Variable Text")
                .capture_key_down(cx.listener(Self::review_key))
                .capture_action(cx.listener(|s, _: &input::Copy, w, cx| s.block_copy(w, cx)))
                .capture_action(cx.listener(|s, _: &input::Cut, w, cx| s.block_copy(w, cx)))
                .capture_action(cx.listener(Self::paste_name))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .h(px(44.))
                        .flex_none()
                        .child(
                            window_frame::title_region()
                                .flex_1()
                                .h_full()
                                .flex()
                                .items_center()
                                .text_size(px(16.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(heading),
                        )
                        .when(!review.too_long, |d| {
                            d.child(
                                div()
                                    .text_color(if flagged > 0 { p.danger } else { p.muted })
                                    .child(total),
                            )
                        })
                        .child(
                            button("close-name-review", tr("关闭 (Esc)"), p)
                                .tab_index(0)
                                .on_click(cx.listener(move |s, e: &gpui::ClickEvent, w, cx| {
                                    if s.current_review(id, e) {
                                        s.close_names(w, cx);
                                    }
                                })),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .flex_wrap()
                        .flex_none()
                        .text_color(p.on_soft)
                        .bg(p.soft)
                        .rounded(general::edge(7.))
                        .px(px(10.))
                        .py(px(6.))
                        .text_size(px(12.))
                        .child(tr("试填仅供核对，复制仍用原名"))
                        .child(tr("未检查目标已有文件"))
                        .when_some(review.clipboard_notice, |d, notice| d.child(notice)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .flex_none()
                        .child(div().w(px(105.)).child(tr("假想目标目录")))
                        .child(div().flex_1().min_w_0().child(review.directory.clone())),
                )
                .when(review.destination == Destination::Unsupported, |d| {
                    d.child(
                        div()
                            .text_color(p.danger)
                            .text_size(px(12.))
                            .child(tr("仅按盘符绝对目录估算长度，当前未估算")),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .flex_none()
                        .child(div().w(px(105.)).child(tr("试填名称")))
                        .child(div().flex_1().min_w_0().child(review.trial.clone()))
                        .child(
                            button("restore-name", tr("恢复原名"), p)
                                .tab_index(0)
                                .on_click(cx.listener(move |s, e: &gpui::ClickEvent, w, cx| {
                                    if s.current_review(id, e)
                                        && s.names.as_ref().is_some_and(|r| r.active + 1 == current)
                                    {
                                        s.restore_name(w, cx);
                                    }
                                })),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .flex_none()
                        .text_size(px(12.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_ellipsis()
                                .text_color(p.muted)
                                .child(original),
                        )
                        .child(tr("↑↓ 切换文件，点击重名提示定位")),
                )
                .when(!active.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(12.))
                            .text_color(
                                if review.too_long || selected.warning(review.destination) {
                                    p.danger
                                } else {
                                    p.muted
                                },
                            )
                            .child(active),
                    )
                })
                .child(
                    div()
                        .flex()
                        .gap(px(10.))
                        .pl(px(44.))
                        .text_size(px(12.))
                        .text_color(p.muted)
                        .child(div().flex_1().child(tr("原名与所在目录")))
                        .child(div().flex_1().child(tr("试填名称与检查结果"))),
                )
                .child(list),
        )
    }
}
