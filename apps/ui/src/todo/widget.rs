use super::*;
use dock::Edge;
use platform_win::locale::tr;
use runtime::WidgetOptions;

mod dock;
mod events;
mod slide;

#[derive(Default)]
pub(super) struct Widget {
    pub options: WidgetOptions,
    pub settings: bool,
    pub opening: bool,
    folded: Option<Edge>,
    motion: slide::Motion,
    composite: bool,
    listening: bool,
    idle: Option<gpui::Task<()>>,
}

impl Widget {
    pub fn folded(&self) -> bool {
        self.folded.is_some()
    }

    pub fn alpha(&self) -> f32 {
        if self.composite {
            1. - f32::from(self.options.transparency) / 100.
        } else {
            1.
        }
    }

    fn available(&self) -> bool {
        self.options.tuck && !self.settings && !self.folded()
    }
}

impl Page {
    pub(super) fn open_widget(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let panel = self.hwnd;
        if panel == 0 {
            return;
        }
        self.request_widget(async move { runtime::widget(panel as HWND) }, w, cx);
    }

    // The tray may be starting an owned GPUI child. Keep that bounded
    // cross-process wait off the window thread and coalesce repeated clicks.
    pub(super) fn request_widget(
        &mut self,
        request: impl Future<Output = Result<(), &'static str>> + Send + 'static,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.widget.opening {
            return;
        }
        self.widget.opening = true;
        cx.notify();
        cx.spawn_in(w, async move |page, cx| {
            let result = cx.background_spawn(request).await;
            let _ = page.update_in(cx, |this, _, cx| {
                this.widget.opening = false;
                if let Err(reason) = result {
                    this.fail(reason, cx);
                } else {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn install_widget(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(hwnd) = self.handle() else {
            return;
        };
        if let Some(rx) = events::install(hwnd) {
            self.widget.listening = true;
            cx.spawn_in(w, async move |owner, cx| {
                while rx.recv().await.is_ok() {
                    let signals = events::take();
                    if owner
                        .update_in(cx, |this, w, cx| {
                            if signals.recover {
                                this.widget.idle = None;
                                this.reset_clip(cx);
                            } else if signals.reveal {
                                this.reveal_widget(cx);
                            }
                            if signals.recover
                                && let Some(hwnd) = this.handle()
                            {
                                desktop::recover_if_lost(hwnd);
                            }
                            if signals.idle {
                                this.arm_tuck(w, cx);
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        self.apply_widget_options(WidgetOptions::load(), false, w, cx);
    }

    fn apply_widget_options(
        &mut self,
        mut options: WidgetOptions,
        save: bool,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.surface != Surface::Widget {
            return;
        }
        if let Some(hwnd) = self.handle() {
            if options.tuck && !self.widget.listening {
                options.tuck = false;
                self.fail("暂时无法启用贴边收起", cx);
            }
            if self.widget.options.transparency != options.transparency {
                match dock::transparency(hwnd, w, options.transparency) {
                    Ok(composite) => self.widget.composite = composite,
                    Err(()) => {
                        options.transparency = self.widget.options.transparency;
                        self.fail("无法设置小窗透明度", cx);
                    }
                }
            }
            if save && !options.save() {
                self.fail("小窗设置仅本次生效", cx);
            }
            events::state(options.tuck, false);
        } else if TEST_PLATFORM {
            self.widget.composite = true;
        }
        self.widget.options = options;
        cx.notify();
    }

    pub(super) fn reveal_widget(&mut self, cx: &mut Context<Self>) {
        self.widget.idle = None;
        if !self.widget.folded() {
            return;
        }
        self.animate_edge(false, cx);
    }

    fn can_tuck(&self, w: &Window, cx: &App) -> bool {
        self.surface == Surface::Widget
            && self.widget.available()
            && !self.saving
            && !self.loading
            && !self.modal()
            && !self.dirty(cx)
            && self.error.is_none()
            && self.menu.is_none()
            && !(w.is_window_active() && self.inline.focus_handle(cx).is_focused(w))
    }

    fn arm_tuck(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.widget.available() || TEST_PLATFORM {
            return;
        }
        // A single deferred check after leaving the window or ending a drag.
        // Recheck the pointer before clipping. No periodic timer runs.
        let timer = cx.background_executor().timer(Duration::from_millis(850));
        self.widget.idle = Some(cx.spawn_in(w, async move |owner, cx| {
            timer.await;
            let _ = owner.update_in(cx, |this, w, cx| {
                let Some(hwnd) = this.handle() else {
                    return;
                };
                if !this.can_tuck(w, cx) || window_frame::resizing(w) {
                    return;
                }
                match dock::prepare(hwnd) {
                    Ok(Some(edge)) => {
                        events::state(true, true);
                        this.widget.folded = Some(edge);
                        this.animate_edge(true, cx);
                    }
                    Ok(None) => {}
                    Err(()) => this.fail("暂时无法启用贴边收起", cx),
                }
            });
        }));
    }

    pub(super) fn toggle_widget_options(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.widget.settings ^= true;
        self.widget.idle = None;
        w.focus(&self.focus, cx);
        if !self.widget.settings {
            self.arm_tuck(w, cx);
        }
        cx.notify();
    }

    pub(super) fn widget_settings(&self, cx: &Context<Self>) -> Div {
        let c = colors();
        let o = self.widget.options;
        let mut steps = row().gap(px(3.)).w_full();
        for n in WidgetOptions::STEPS {
            let label = format!("{n}%");
            steps = steps.child(
                tap(("widget-transparency", n as usize), label.clone())
                    .flex_1()
                    .justify_center()
                    .px(px(1.))
                    .border_color(rgb(c.divider))
                    .when(o.transparency == n, |d| {
                        d.bg(rgb(c.selected)).text_color(rgb(c.selected_ink))
                    })
                    .child(text(label))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        let options = WidgetOptions {
                            transparency: n,
                            ..this.widget.options
                        };
                        this.apply_widget_options(options, true, w, cx);
                    })),
            );
        }
        column().size_full().child(self.bar("小窗设置", cx)).child(
            column()
                .flex_1()
                .gap(px(6.))
                .px(px(11.))
                .pt(px(6.))
                .child(
                    row().child(bold(tr("透明度"))).child(fill()).child(
                        button("widget-reset", "恢复默认", "")
                            .h(px(25.))
                            .text_color(rgb(c.link))
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.apply_widget_options(WidgetOptions::default(), true, w, cx)
                            })),
                    ),
                )
                .child(steps)
                .child(
                    check_button("widget-tuck", "贴边收起", o.tuck).on_click(cx.listener(
                        |this, _, w, cx| {
                            let options = WidgetOptions {
                                tuck: !this.widget.options.tuck,
                                ..this.widget.options
                            };
                            this.apply_widget_options(options, true, w, cx);
                        },
                    )),
                )
                .child(muted(tr("拖至屏幕边缘，移开鼠标收起。")))
                .child(muted(tr("悬停在边条或从托盘打开即可展开。"))),
        )
    }
}

#[cfg(all(test, todo_view_tests))]
pub(super) fn preview_fold(p: &mut Page, w: &Window, cx: &mut Context<Page>) -> bool {
    if !p.can_tuck(w, cx) {
        return false;
    }
    p.widget.folded = Some(Edge::Right);
    cx.notify();
    true
}
