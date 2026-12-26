use super::*;
use platform_win::locale::tr;
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::*,
};

const QUICK: &str = "快记待办";
const WIDGET: &str = "桌面待办";
const IMPORT: &str = "转为待办";

pub(crate) fn launch() {
    let Ok(message) = runtime::read_launch() else {
        return;
    };
    let (surface, incoming, title, initial, minimum) = match message {
        runtime::Launch::Quick { previous } => (
            Surface::Quick(previous),
            None,
            QUICK,
            [490., 399.],
            [380., 316.],
        ),
        runtime::Launch::Widget => (Surface::Widget, None, WIDGET, [348., 434.], [300., 224.]),
        runtime::Launch::Import(t) => {
            (Surface::Import, Some(t), IMPORT, [626., 636.], [436., 360.])
        }
    };
    window_frame::run_tool(
        title,
        initial,
        minimum,
        |cx| {
            motion::refresh(cx);
            input::bind(cx);
        },
        move |w, cx| {
            palette::Palette::load(w);
            Page::create(surface, incoming, w, cx)
        },
        runtime::ready,
    );
}

pub(super) fn recover_if_lost(hwnd: HWND) {
    if unsafe { IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0 } {
        return;
    }
    let mut rect = RECT::default();
    if unsafe {
        GetWindowRect(hwnd, &mut rect) != 0
            && MonitorFromRect(&rect, MONITOR_DEFAULTTONULL).is_null()
    } {
        recover(hwnd);
    }
}

fn fitted(work: RECT, old: RECT) -> Option<(i32, i32, i32, i32)> {
    let (ww, wh) = (work.right - work.left, work.bottom - work.top);
    let (width, height) = (
        (old.right - old.left).min(ww),
        (old.bottom - old.top).min(wh),
    );
    if width <= 0 || height <= 0 {
        return None;
    }
    Some((
        work.left + (ww - width) / 2,
        work.top + (wh - height) / 3,
        width,
        height,
    ))
}

// Presenting an existing desktop list is also the recovery gesture for
// a disconnected display. Only move a window outside the target work area.
fn recover(hwnd: HWND) {
    unsafe {
        let mut cursor = POINT::default();
        let mut rect = RECT::default();
        if GetCursorPos(&mut cursor) == 0 || GetWindowRect(hwnd, &mut rect) == 0 {
            return;
        }
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return;
        }
        let work = info.rcWork;
        // The invisible resize frame extends beyond the work area when
        // the widget is flush with an edge. Preserve a fully visible client.
        let mut client = RECT::default();
        let mut origin = POINT::default();
        let visible =
            if GetClientRect(hwnd, &mut client) != 0 && ClientToScreen(hwnd, &mut origin) != 0 {
                RECT {
                    left: origin.x,
                    top: origin.y,
                    right: origin.x + client.right,
                    bottom: origin.y + client.bottom,
                }
            } else {
                rect
            };
        if visible.left >= work.left
            && visible.top >= work.top
            && visible.right <= work.right
            && visible.bottom <= work.bottom
        {
            return;
        }
        if let Some((x, y, w, h)) = fitted(work, rect) {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                x,
                y,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

impl Page {
    pub(super) fn install_tool(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let label = match self.surface {
            Surface::Widget => WIDGET,
            Surface::Quick(_) => QUICK,
            _ => IMPORT,
        };
        window_frame::install(w, cx, Some(label));
        if self.surface == Surface::Widget {
            self.install_widget(w, cx);
        }
        let owner = cx.weak_entity();
        w.on_window_should_close(cx, move |w, cx| {
            owner
                .update(cx, |this, cx| this.can_leave(Leave::Close, w, cx))
                .unwrap_or(true)
        });
        home::updates::listen(w, runtime::PRESENT, cx, |this, cx| {
            this.reveal_widget(cx);
            if let Some(hwnd) = this.handle() {
                recover(hwnd);
            }
            cx.notify();
        });
        w.focus(&self.focus, cx);
    }

    pub(super) fn close_tool(&self, w: &mut Window) {
        if self.saving || self.surface == Surface::Main {
            return;
        }
        if matches!(self.surface, Surface::Quick(_))
            && let Some(panel) = self.handle()
        {
            runtime::restore_previous(panel);
        }
        w.remove_window();
    }

    fn pin(&mut self, cx: &mut Context<Self>) {
        let Some(hwnd) = self.handle() else {
            return;
        };
        let order = if self.pinned {
            HWND_NOTOPMOST
        } else {
            HWND_TOPMOST
        };
        if unsafe {
            SetWindowPos(
                hwnd,
                order,
                0,
                0,
                0,
                0,
                SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE,
            )
        } != 0
        {
            self.pinned = !self.pinned;
            cx.notify();
        } else {
            self.fail("未能更改置顶状态", cx);
        }
    }

    pub(super) fn bar(&self, label: &'static str, cx: &Context<Self>) -> Div {
        let c = colors();
        row()
            .h(px(43.))
            .flex_none()
            .gap(px(3.))
            .px(px(9.))
            .border_b_1()
            .border_color(rgb(c.divider))
            .child(
                window_frame::title_region()
                    .flex()
                    .items_center()
                    .flex_1()
                    .h_full()
                    .gap(px(8.))
                    .pl(px(4.))
                    .child(glyph("\u{e7c2}", 14., rgb(c.secondary)))
                    .child(bold(platform_win::locale::tr(label)).text_size(px(14.))),
            )
            .when(self.surface == Surface::Widget, |d| {
                let d = d.child(
                    small(
                        "widget-options",
                        if self.widget.settings {
                            "返回待办"
                        } else {
                            "小窗设置"
                        },
                        if self.widget.settings {
                            "\u{e72b}"
                        } else {
                            "\u{e713}"
                        },
                    )
                    .when(self.widget.settings, |d| d.bg(rgb(c.selected)))
                    .on_click(cx.listener(|this, _, w, cx| this.toggle_widget_options(w, cx))),
                );
                let d = d.when(self.undo.is_some() && !self.widget.settings, |d| {
                    d.child(
                        small("widget-undo", "撤销上次操作", "\u{e7a7}")
                            .on_click(cx.listener(|this, _, w, cx| this.undo(w, cx))),
                    )
                });
                d.child(
                    small(
                        "top-todo",
                        if self.pinned {
                            "取消置顶"
                        } else {
                            "置顶"
                        },
                        "\u{e718}",
                    )
                    .aria_toggled(if self.pinned {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .when(self.pinned, |d| d.bg(rgb(c.selected)))
                    .on_click(cx.listener(|this, _, _, cx| this.pin(cx))),
                )
            })
            .child(
                small("close-todo", "关闭", "\u{e711}")
                    .when(self.dialog == Some(Dialog::Compose), |d| {
                        d.track_focus(&self.dialog_first)
                    })
                    .on_click(cx.listener(|this, _, w, cx| {
                        if this.can_leave(Leave::Close, w, cx) {
                            this.close_tool(w);
                        }
                    })),
            )
    }

    pub(super) fn widget(&self, cx: &mut Context<Self>) -> Div {
        if self.widget.folded() {
            return self.widget.grip(cx);
        }
        if self.widget.settings {
            return self.widget_settings(cx);
        }
        let c = colors();
        let mut tabs = row()
            .flex_none()
            .bg(rgb(c.raised))
            .p(px(3.))
            .rounded(edge(7.))
            .mx(px(10.))
            .my(px(7.));
        for (i, view) in [View::Next, View::Today].into_iter().enumerate() {
            let n = self.rows.counts.get(&view).copied().unwrap_or_default();
            let label = format!("{} {n}", view_label(view).0);
            let active = self.view == view;
            tabs = tabs.child(
                tap(("widget-view", i), label.clone())
                    .flex_1()
                    .justify_center()
                    .h(px(28.))
                    .when(active, |d| {
                        d.bg(rgb(c.surface))
                            .shadow_sm()
                            .text_color(rgb(c.link))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                    })
                    .child(text(label))
                    .on_click(cx.listener(move |this, _, w, cx| this.switch(view, w, cx))),
            );
        }
        column()
            .size_full()
            .child(self.bar(WIDGET, cx))
            .child(tabs)
            .child(
                column()
                    .flex_1()
                    .px(px(7.))
                    .child(self.list_view(cx))
                    .child(self.inline(cx)),
            )
    }

    pub(super) fn import_status(&self, cx: &Context<Self>) -> Div {
        let c = colors();
        let saved = self.standalone_success;
        let quick = matches!(self.surface, Surface::Quick(_));
        column()
            .size_full()
            .child(self.bar(if quick { QUICK } else { IMPORT }, cx))
            .child(
                column()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .child(glyph(
                        if saved { "\u{e930}" } else { "\u{e823}" },
                        28.,
                        rgb(c.success),
                    ))
                    .child(bold(tr(if !saved {
                        "正在读取待办…"
                    } else if self.undo.is_some() {
                        "待办已保存"
                    } else {
                        "操作已完成"
                    })))
                    .when(saved, |d| {
                        d.child(
                            row()
                                .gap(px(8.))
                                .when(self.undo.is_some(), |d| {
                                    d.child(
                                        button("undo-import", "撤销本次转入", "\u{e7a7}").on_click(
                                            cx.listener(|this, _, w, cx| this.undo(w, cx)),
                                        ),
                                    )
                                })
                                .when(quick, |d| {
                                    d.child(button("next-quick", "继续快记", "").on_click(
                                        cx.listener(|this, _, w, cx| {
                                            this.standalone_success = false;
                                            this.open_dialog(Dialog::Compose, w, cx)
                                        }),
                                    ))
                                })
                                .child(
                                    primary("done-import", "完成", "")
                                        .on_click(cx.listener(|this, _, w, _| this.close_tool(w))),
                                ),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recover_removed_monitor_and_negative_origins() {
        let work = RECT {
            left: -1200,
            top: -10,
            right: 0,
            bottom: 790,
        };
        let mut old = RECT {
            left: 2200,
            top: 200,
            right: 2550,
            bottom: 700,
        };
        assert_eq!(fitted(work, old), Some((-775, 90, 350, 500)));
        old.right = 4500;
        old.bottom = 1600;
        assert_eq!(fitted(work, old), Some((-1200, -10, 1200, 800)));
    }
}
