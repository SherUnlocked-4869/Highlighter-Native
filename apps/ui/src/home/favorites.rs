//! The favorites tab launches existing commands. It never records a shortcut.
use super::*;
use highlighter_host::settings::favorites::LIMIT;

fn commands(list: &Favorites, pause_available: bool) -> Vec<QuickCommand> {
    list.ids()
        .iter()
        .copied()
        .filter(|&id| id != RECORD_TOGGLE_PAUSE || pause_available)
        .filter_map(|id| {
            quick_commands()
                .find(|(group, row)| *group != SHORTCUTS_TAB && row.0 == id)
                .map(|(_, row)| row)
        })
        .collect()
}

impl Home {
    fn shows_command(&self, cmd: usize) -> bool {
        match self.current_route() {
            Route(0, 1) => true,
            Route(0, FAVORITES_TAB) => self.favorites.ids().contains(&cmd),
            _ => false,
        }
    }

    pub(super) fn shows_recording(&self) -> bool {
        self.shows_command(RECORD_TOGGLE) || self.shows_command(RECORD_TOGGLE_PAUSE)
    }

    pub(super) fn shows_proxy(&self) -> bool {
        self.shows_command(TOGGLE_PROXY)
    }

    pub(super) fn favorite_key(&self, cmd: usize, tile: bool) -> Div {
        let Some(index) = KEY_COMMANDS.iter().position(|&id| id == cmd) else {
            return div();
        };
        // Reserve exactly the same space before the first settings reply and
        // for unbound actions. A long chord must not resize its click target.
        let slot = div().flex_none().flex().items_center().h(px(24.))
            .when(tile, |d| d.w_full().justify_center().px(px(4.)))
            .when(!tile, |d| d.w(gpui::relative(0.33)).max_w(px(160.)).justify_end());
        let key = self.keys[index];
        if self.states == 0 || key as u32 == 0 {
            return slot;
        }
        let conflict = key & (1 << 32) != 0 || self.states & 128 != 0;
        let value = self.key_labels[index].clone();
        let label = if conflict {
            let mark = if self.states & 128 != 0 { "Ⅱ" } else { "!" };
            format!("{mark} {value}").into()
        } else {
            value
        };
        slot.child(div()
            .id(("quick-chord", cmd))
            .min_w_0()
            .max_w_full()
            .px(px(7.))
            .py(px(2.))
            .rounded(general::edge(5.))
            .font_family("Cascadia Mono")
            .text_size(px(12.))
            .line_height(px(18.))
            .text_ellipsis()
            .bg(rgb(if conflict { 0xffedeb } else { 0xf3f6fa }))
            .text_color(rgb(if conflict { 0xad342f } else { 0x244363 }))
            .child(label.clone())
            .tooltip(move |_, cx| cx.new(|_| crate::panel_chrome::Tooltip(label.clone())).into()))
    }

    pub(super) fn finish_favorites(&mut self, save: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &self.favorite_draft else {
            return;
        };
        if save {
            if draft.ids().is_empty() {
                self.message = Some("请至少选择一项常用操作");
                cx.notify();
                return;
            }
            if !draft.save() {
                self.message = Some("设置未能保存，请检查程序位置或当前账户权限");
                cx.notify();
                return;
            }
            self.favorites = draft.clone();
        }
        self.favorite_draft = None;
        self.message = None;
        self.quick_scroll[FAVORITES_TAB].set_offset(gpui::point(px(0.), px(0.)));
        self.desktop_status(w, cx);
        w.focus(&self.quick_focus[FAVORITES_TAB], cx);
        cx.notify();
    }

    fn favorite_buttons(&self, footer: usize, enabled: bool, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(8.))
            .child(
                control(("favorites-cancel", footer), "取消", false)
                    .on_click(cx.listener(|this, _, w, cx| this.finish_favorites(false, w, cx))),
            )
            .child(
                action_button(("favorites-save", footer), tr("保存").into(), true, enabled).when(
                    enabled,
                    |button| {
                        button.on_click(
                            cx.listener(|this, _, w, cx| this.finish_favorites(true, w, cx)),
                        )
                    },
                ),
            )
    }

    pub(super) fn favorites_page(&self, page: Div, tabs: Div, cx: &mut Context<Self>) -> Div {
        let header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(tabs);
        let Some(draft) = &self.favorite_draft else {
            let page = page.child(header.child(
                control("edit-favorites", "编辑常用", false).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.message = None;
                        this.favorite_draft = Some(this.favorites.clone());
                        cx.notify();
                    },
                )),
            ));
            let rows = commands(&self.favorites, self.pause_available());
            if rows.is_empty() {
                return page.child(note("录制中可用"));
            }
            return page.child(
                self.quick_group("点击整行执行，快捷键仅供查看", &rows, false, cx)
                    .flex_none(),
            );
        };

        let count = draft.ids().len();
        let mut page =
            page.child(header.child(self.favorite_buttons(0, count != 0, cx)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(10.))
                        .child(
                            switch("favorites-startup", "启动时显示常用", draft.startup)
                                .tab_index(0)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(list) = &mut this.favorite_draft {
                                        list.startup = !list.startup;
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(tr("启动时显示常用"))
                        .child(div().flex_1())
                        .child(control("reset-favorites", "恢复推荐", false).on_click(
                            cx.listener(|this, _, _, cx| {
                                if let Some(list) = &mut this.favorite_draft {
                                    let startup = list.startup;
                                    *list = Favorites::default();
                                    list.startup = startup;
                                    this.message = None;
                                    cx.notify();
                                }
                            }),
                        )),
                )
                .child(note(platform_win::tr_format!(
                    "已选 {count}/{LIMIT}。按勾选顺序排列，取消后重新勾选可移到末尾。",
                    "{count}/{LIMIT} selected. Re-select an action to move it to the end.",
                    "已選 {count}/{LIMIT}。依勾選順序排列，取消後重新勾選可移到末尾。"
                )));
        for (tab, rows) in QUICK_GROUPS[..SHORTCUTS_TAB].iter().enumerate() {
            let mut choices = div().flex().flex_wrap().gap(px(8.)).w_full();
            for &(id, name, _, _) in *rows {
                let index = draft.ids().iter().position(|&selected| selected == id);
                let enabled = index.is_some() || count < LIMIT;
                let label = match index {
                    Some(i) => format!("{}  {}", i + 1, tr(name)),
                    None => tr(name).to_owned(),
                };
                choices = choices.child(
                    action_button(
                        ("favorite-choice", id),
                        label.into(),
                        index.is_some(),
                        enabled,
                    )
                    .aria_toggled(if index.is_some() {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .when(enabled, |button| {
                        button.on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(list) = &mut this.favorite_draft
                                && list.toggle(id)
                            {
                                this.message = None;
                                cx.notify();
                            }
                        }))
                    }),
                );
            }
            page = page.child(title(TABS[tab])).child(choices);
        }
        page.child(self.favorite_buttons(1, count != 0, cx).justify_end())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn favorite_order_keeps_every_launchable_command_and_hides_idle_pause() {
        let mut list = Favorites::default();
        let rows = commands(&list, false);
        assert_eq!(rows.iter().map(|r| r.0).collect::<Vec<_>>(), list.ids());
        for cmd in list.ids().to_vec() {
            list.toggle(cmd);
        }
        for cmd in KEY_COMMANDS {
            if cmd == SELECTION_KEY {
                assert!(!list.toggle(cmd));
                continue;
            }
            assert!(list.toggle(cmd));
            assert_eq!(commands(&list, true)[0].0, cmd);
            assert_eq!(
                commands(&list, false).is_empty(),
                cmd == RECORD_TOGGLE_PAUSE
            );
            assert!(list.toggle(cmd));
        }
        assert!(!Route(0, FAVORITES_TAB).settings());
    }
}
