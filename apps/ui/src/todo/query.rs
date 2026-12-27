//! Four always-visible, live conditions. Range edits are tentative until
//! the second click, so Escape never changes the existing result set.
use super::*;
use dates::Pick;
use model::DateRange;
use platform_win::locale::tr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RangeField {
    Due,
    Created,
}

impl RangeField {
    fn label(self) -> &'static str {
        match self {
            Self::Due => "截止时间区间",
            Self::Created => "创建时间区间",
        }
    }
    fn range(self, f: &Filter) -> Option<DateRange> {
        match self {
            Self::Due => f.due_range,
            Self::Created => f.created_range,
        }
    }
}

#[derive(Default)]
pub(super) struct Query {
    first: i64,
    start: Option<i64>,
}

impl Page {
    // The selected list is navigation context. Clear both the four text/date
    // conditions and the two live switches without losing the current list.
    pub(super) fn has_query(&self) -> bool {
        let f = &self.filter;
        !f.query.is_empty()
            || !f.tag.is_empty()
            || f.due_range.is_some()
            || f.created_range.is_some()
            || f.star
            || f.week
    }

    pub(super) fn clear_query(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.has_query() {
            self.set_filter(
                Filter {
                    list: self.filter.list,
                    ..Default::default()
                },
                w,
                cx,
            );
            self.refresh(false, cx);
        } else if self.smart.is_some() {
            self.reset_filters(w, cx);
        }
        w.focus(&self.focus, cx);
    }

    pub(super) fn quick_filters(&self, width: f32, cx: &Context<Self>) -> Div {
        let short = width < if self.smart.is_some() { 660. } else { 510. };
        let c = colors();
        let toggle = |id: &'static str, label: &'static str, compact: &'static str, active| {
            let full = tr(label);
            check_button(id, if short { compact } else { label }, active)
                .h(px(27.))
                .px(px(5.))
                .gap(px(4.))
                .flex_none()
                .aria_label(full)
                .debug_selector(|| label.into())
                .when(active, |d| {
                    d.bg(rgb(c.selected)).text_color(rgb(c.selected_ink))
                })
                .when(short, |d| {
                    d.tooltip(move |_, cx| cx.new(|_| crate::panel_chrome::Hint(full)).into())
                })
        };
        row()
            .flex_none()
            .gap(px(3.))
            .child(
                toggle("query-star", "只看星标", "星标", self.filter.star).on_click(cx.listener(
                    |this, _, w, cx| {
                        this.filter.star ^= true;
                        this.refresh_query(w, cx);
                    },
                )),
            )
            .child(
                toggle(
                    "query-week",
                    "近 7 天（含逾期）",
                    "7 天及逾期",
                    self.filter.week,
                )
                .on_click(cx.listener(|this, _, w, cx| {
                    this.filter.week ^= true;
                    this.refresh_query(w, cx);
                })),
            )
    }

    fn refresh_query(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.rows.folded.clear();
        self.refresh(false, cx);
        w.focus(&self.focus, cx);
    }

    fn query_tag(&mut self, cx: &Context<Self>) -> Button {
        let selected = !self.filter.tag.is_empty();
        let caption = if selected { format!("#{}", self.filter.tag) } else { tr("标签").into() };
        let trash = self.view == View::Trash && !self.agenda.open;
        self.form.list_picker.field(
            "query-tag",
            tr("标签"),
            caption,
            None,
            selected.then(|| self.filter.tag.clone()),
            || menus::Tags::snapshot(&mut self.menu_tags, &self.board, trash),
            |this, key, _, cx| {
                this.filter.tag = key.unwrap_or_default();
                this.rows.folded.clear();
                this.refresh(false, cx);
            },
            cx,
        )
        .debug_selector(|| "标签".into())
        .h(px(36.))
        .when(selected, |d| d.border_color(rgb(colors().link)).text_color(rgb(colors().link)))
    }

    fn range_field(&self, field: RangeField, cx: &Context<Self>) -> Div {
        let c = colors();
        let value = field.range(&self.filter);
        let label = tr(field.label());
        let button = tap(("query-range", field as usize), label)
            .h(px(36.))
            .gap(px(4.))
            .px(px(7.))
            .bg(rgb(c.surface))
            .border_color(rgb(if value.is_some() { c.link } else { c.divider }))
            .child(if let Some(range) = value {
                let start = format_day(range.start);
                let end = format_day(range.end);
                let days = if range.start == range.end {
                    start.clone()
                } else {
                    format!("{} ~ {}", &start[5..], &end[5..])
                };
                let year = if range.start == range.end {
                    String::new()
                } else if start[..4] == end[..4] {
                    format!(" · {}", &start[..4])
                } else {
                    format!(" · {}/{}", &start[..4], &end[..4])
                };
                let name = tr(if field == RangeField::Due {
                    "截止时间"
                } else {
                    "创建时间"
                });
                column()
                    .flex_1()
                    .text_color(rgb(c.link))
                    .child(
                        text(format!("{name}{year}"))
                            .text_size(px(10.))
                            .line_height(px(13.)),
                    )
                    .child(text(days).text_size(px(12.)).line_height(px(16.)))
            } else {
                text(label).flex_1().text_color(rgb(c.secondary))
            })
            .child(glyph("\u{e787}", 13., rgb(c.secondary)));
        dates::trigger(button, cx, move |this, anchor, w, cx| {
            this.menu_anchor = anchor;
            this.query = Query {
                first: dates::pair_start(value.map_or(day(this.at), |r| r.start)),
                start: None,
            };
            this.menu(Menu::Range(field), cx);
            w.focus(&this.focus, cx);
        })
    }

    pub(super) fn queries(&mut self, width: f32, cx: &Context<Self>) -> Div {
        let c = colors();
        let narrow = width < 540.;
        let keyword = row()
            .flex_1()
            .h(px(36.))
            .pl(px(8.))
            .gap(px(2.))
            .rounded(edge(6.))
            .border_1()
            .bg(rgb(c.surface))
            .border_color(rgb(if self.filter.query.is_empty() {
                c.divider
            } else {
                c.link
            }))
            .debug_selector(|| "query-keyword".into())
            .child(glyph("\u{e721}", 13., rgb(c.secondary)))
            .child(div().flex_1().min_w_0().child(self.search.clone()));
        let clear = small("todo-clear", "清除筛选", "\u{e894}")
            .flex_none()
            .when(!self.has_query() && self.smart.is_none(), |v| {
                v.opacity(0.45)
            })
            .on_click(cx.listener(|this, _, w, cx| {
                this.clear_query(w, cx);
            }));
        let label = self
            .query_tag(cx)
            .w(px(if narrow {
                130.
            } else {
                (width * 0.17).clamp(84., 165.)
            }))
            .flex_none();
        let due = self.range_field(RangeField::Due, cx).flex_1();
        let created = self.range_field(RangeField::Created, cx).flex_1();
        let fields = if narrow {
            column()
                .gap(px(6.))
                .child(row().gap(px(6.)).child(keyword).child(label).child(clear))
                .child(row().gap(px(6.)).child(due).child(created))
        } else {
            row()
                .gap(px(7.))
                .child(keyword)
                .child(label)
                .child(due)
                .child(created)
                .child(clear)
        };
        fields
            .flex_none()
            .w_full()
            .debug_selector(|| "todo-query-fields".into())
    }

    fn apply_range(
        &mut self,
        field: RangeField,
        value: Option<DateRange>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match field {
            RangeField::Due => self.filter.due_range = value,
            RangeField::Created => self.filter.created_range = value,
        }
        self.query.start = None;
        self.refresh_query(w, cx);
    }

    fn pick_range(
        &mut self,
        field: RangeField,
        pick: Pick,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match pick {
            Pick::Shift(step) => {
                if let Some(month) = dates::shift(self.query.first, step) {
                    self.query.first = dates::pair_start(month);
                }
            }
            Pick::Day(date) => {
                if let Some(start) = self.query.start {
                    return self.apply_range(field, Some(DateRange::between(start, date)), w, cx);
                }
                self.query.start = Some(date);
            }
        }
        cx.notify();
    }

    pub(super) fn range_menu(&self, field: RangeField, cx: &Context<Self>) -> Div {
        let today = day(self.at);
        let range = field.range(&self.filter);
        let selection = self.query.start.map(|d| DateRange::between(d, d)).or(range);
        let start = self.query.start.or(range.map(|v| v.start));
        let end = if self.query.start.is_some() {
            None
        } else {
            range.map(|v| v.end)
        };
        let label = |at: Option<i64>, fallback| {
            at.map(format_day)
                .unwrap_or_else(|| tr(fallback).to_owned())
        };
        let mut body = row().w_full().items_start().gap(px(9.));
        for i in 0..2 {
            let first = dates::shift(self.query.first, i as i32).unwrap_or(self.query.first);
            let owner = cx.weak_entity();
            if i == 1 {
                body = body.child(div().w(px(1.)).h(px(208.)).bg(rgb(colors().divider)));
            }
            body = body.child(dates::month(
                first,
                today,
                selection,
                26.,
                i,
                true,
                move |action, w, cx| {
                    let _ = owner.update(cx, |this, cx| this.pick_range(field, action, w, cx));
                },
            ));
        }
        column()
            .debug_selector(|| "range-calendar".into())
            .gap(px(6.))
            .p(px(6.))
            .child(
                row()
                    .gap(px(8.))
                    .px(px(5.))
                    .h(px(24.))
                    .child(muted(tr(field.label())))
                    .child(fill())
                    .child(text(label(start, "开始日期")))
                    .child(muted("~"))
                    .child(
                        text(label(end, "结束日期")).when(self.query.start.is_some(), |v| {
                            v.text_color(rgb(colors().link))
                        }),
                    )
                    .child(glyph("\u{e787}", 13., rgb(colors().secondary))),
            )
            .child(line())
            .child(body)
            .child(line())
            .child(
                row()
                    .gap(px(5.))
                    .child(button("query-clear-range", "清除", "").on_click(
                        cx.listener(move |this, _, w, cx| this.apply_range(field, None, w, cx)),
                    ))
                    .child(fill())
                    .child(button("query-today", "今天", "").on_click(cx.listener(
                        move |this, _, w, cx| {
                            this.apply_range(field, Some(DateRange::between(today, today)), w, cx)
                        },
                    )))
                    .child(primary("query-confirm", "确定", "").on_click(cx.listener(
                        move |this, _, w, cx| this.apply_range(field, selection, w, cx),
                    ))),
            )
    }
}
