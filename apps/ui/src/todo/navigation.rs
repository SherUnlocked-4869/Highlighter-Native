//! Task navigation is local to the workbench, independent of the app rail.
use super::*;
use platform_win::locale::tr;

impl Page {
    pub(super) fn rail_width(&self, l: Layout) -> f32 {
        if self.agenda.open {
            // The calendar is its own workspace. “列表” restores the previous list.
            return 0.;
        }
        l.rail
    }

    fn nav_view(&self, view: View, cx: &Context<Self>) -> Button {
        let c = colors();
        let (name, mark) = view_label(view);
        let count = self.rows.counts.get(&view).copied().unwrap_or_default();
        let active = self.view == view && self.smart.is_none() && self.filter.list.is_none();
        let label = if matches!(view, View::Done | View::Trash | View::Wait) {
            name.to_owned()
        } else {
            format!("{name} {count}")
        };
        let ink = rgb(if active { c.selected_ink } else { c.secondary });
        tap(("todo-nav-view", view as usize), label)
            .w_full()
            .flex_none()
            .gap(px(8.))
            .px(px(8.))
            .aria_toggled(if active {
                Toggled::True
            } else {
                Toggled::False
            })
            .when(active, |d| {
                d.bg(rgb(c.selected))
                    .text_color(ink)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
            })
            .child(glyph(mark, 14., ink))
            .child(text(name).flex_1())
            .child(muted(count.to_string()).text_color(ink).flex_none())
            .on_click(cx.listener(move |this, _, w, cx| this.switch(view, w, cx)))
    }

    pub(super) fn navigation(&self, width: f32, cx: &Context<Self>) -> Div {
        let c = colors();
        let mut rail = column().flex_none().w_full().gap(px(2.));
        for view in [View::Next, View::Today, View::All, View::Wait] {
            rail = rail.child(self.nav_view(view, cx));
        }
        rail = rail
            .child(line().my(px(5.)))
            .child(
                row()
                    .pl(px(8.))
                    .child(
                        muted(tr("我的清单"))
                            .flex_1()
                            .font_weight(gpui::FontWeight::SEMIBOLD),
                    )
                    .child(
                        small("new-todo-list", "新建清单", "\u{e710}")
                            .size(px(25.))
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.open_dialog(Dialog::List(0), w, cx)
                            })),
                    ),
            )
            .child(self.nav_view(View::Inbox, cx));
        for list in &self.board.lists {
            let id = list.id;
            let active = self.filter.list == Some(id) && self.smart.is_none();
            rail = rail.child(
                row()
                    .w_full()
                    .flex_none()
                    .rounded(edge(7.))
                    .when(active, |d| d.bg(rgb(c.selected)))
                    .child(
                        tap(("todo-list", id as usize), list.name.clone())
                            .flex_1()
                            .gap(px(6.))
                            .pl(px(8.))
                            .pr(px(2.))
                            .aria_toggled(if active {
                                Toggled::True
                            } else {
                                Toggled::False
                            })
                            .child(glyph("\u{e8b7}", 14., tool_ink(list.color as usize)))
                            .child(text(list.name.clone()).flex_1())
                            .child(
                                muted(self.rows.lists.get(&id).copied().unwrap_or(0).to_string())
                                    .flex_none(),
                            )
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.select_scope((!active).then_some(id), None, w, cx);
                            })),
                    )
                    .child(
                        small(("edit-todo-list", id as usize), "编辑清单", "\u{e712}")
                            .size(px(21.))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.open_dialog(Dialog::List(id), w, cx);
                            })),
                    ),
            );
        }
        rail = rail
            .child(self.smart_rail(cx))
            .child(line().my(px(5.)))
            .child(self.nav_view(View::Done, cx))
            .child(self.nav_view(View::Trash, cx));
        column()
            .h_full()
            .w(px(width))
            .flex_none()
            .pr(px(9.))
            .border_r_1()
            .border_color(rgb(c.divider))
            .debug_selector(|| "todo-local-navigation".into())
            .child(
                column()
                    .id("todo-navigation-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .pb(px(6.))
                    .child(rail),
            )
    }

    pub(super) fn select_scope(
        &mut self,
        list: Option<u64>,
        smart: Option<u64>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modal() || self.saving {
            return;
        }
        self.graph = None;
        self.selected = None;
        self.view = View::All;
        self.menu = None;
        self.multi = false;
        self.checked.clear();
        self.rows.folded.clear();
        self.smart = smart;
        self.set_filter(
            Filter {
                list,
                ..Default::default()
            },
            w,
            cx,
        );
        self.refresh(false, cx);
        w.focus(&self.focus, cx);
    }
}
