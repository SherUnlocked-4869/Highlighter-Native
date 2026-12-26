//! Transient text-only review. Only Send after the read-only second step
//! authorizes translation. A local task offer has a separate wire tag.
mod draft;
use super::*;
use draft::Draft;
use highlighter_host::comparison::proofread::{Open, Recheck, Submission};
use platform_win::locale::pick;

fn title() -> &'static str {
    pick("选段翻译", "Translate selected passages", "選段翻譯")
}

pub(crate) fn launch() {
    let Ok((mut input, mut output)) = platform_win::session::proofread_editor() else {
        return;
    };
    let Ok(message) = Open::receive(&mut input) else {
        return;
    };
    let owner = message.owner;
    let Some(draft) = Draft::new(message) else {
        return;
    };
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(owner as HWND, &mut rect) } == 0 {
        return;
    }
    let topmost = unsafe { GetWindowLongW(owner as HWND, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0 };
    let (submit, requests) = async_channel::bounded::<Submission>(1);
    let (answer, replies) = async_channel::bounded::<Recheck>(1);
    if std::thread::Builder::new()
        .name("proof-pipe".into())
        .spawn(move || {
            while let Ok(selection) = requests.recv_blocking() {
                if selection.send(&mut output).is_err() {
                    break;
                }
                let Ok(reply) = Recheck::receive(&mut input) else {
                    break;
                };
                if answer.send_blocking(reply).is_err() {
                    break;
                }
            }
        })
        .is_err()
    {
        return;
    }
    gpui_platform::application().run(move |cx: &mut App| {
        input::bind(cx);
        let monitor = unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST) };
        let Some(display) = cx
            .displays()
            .into_iter()
            .find(|d| u64::from(d.id()) == monitor as u64)
            .or_else(|| home::display(cx))
        else {
            cx.quit();
            return;
        };
        let work = display.visible_bounds();
        let width = px(850.).min(work.size.width);
        let height = px(600.).min(work.size.height);
        let bounds = Bounds::new(
            gpui::point(
                work.left() + (work.size.width - width) / 2.,
                work.top() + (work.size.height - height) / 3.,
            ),
            size(width, height),
        );
        let options = WindowOptions {
            display_id: Some(display.id()),
            show: false,
            focus: false,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(510.).min(width), px(380.).min(height))),
            titlebar: Some(TitlebarOptions {
                title: Some(title().into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let open = cx.open_window(options, move |w, cx| {
            cx.new(|cx: &mut Context<Proof>| {
                window_frame::install(w, cx, None);
                Palette::load(w);
                let hwnd = home::handle(w);
                platform_win::draft::mark(hwnd, false, false);
                let handle = hwnd.map(|v| v as usize);
                let view = cx.weak_entity();
                w.on_window_should_close(cx, move |w, cx| {
                    view.update(cx, |this, cx| this.can_close(w, cx))
                        .unwrap_or(true)
                });
                cx.observe_window_activation(w, |_, w, cx| {
                    if w.is_window_active() {
                        Palette::load(w);
                        w.set_window_title(title());
                        cx.notify();
                    }
                })
                .detach();
                let focus = cx.focus_handle();
                w.focus(&focus, cx);
                let editor = input::field(cx, w, title(), "", 1, draft.text[0].clone());
                editor.update(cx, |f, _| f.multiline(edit_lines(w)));
                cx.observe_window_bounds(w, |this, w, cx| {
                    this.editor.update(cx, |f, cx| {
                        f.set_rows(edit_lines(w));
                        cx.notify();
                    });
                })
                .detach();
                cx.observe(&editor, move |this, field, cx| {
                    if !this.draft.submitting
                        && this.draft.preview.is_none()
                        && !field.read(cx).composing()
                    {
                        this.capture(cx);
                        platform_win::draft::mark(
                            handle.map(|v| v as HWND),
                            this.draft.dirty() || this.invalid,
                            false,
                        );
                    }
                })
                .detach();
                cx.spawn_in(w, async move |this, cx| {
                    if let Some(hwnd) = handle
                        && topmost
                    {
                        unsafe {
                            SetWindowPos(
                                hwnd as HWND,
                                HWND_TOPMOST,
                                0,
                                0,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE,
                            );
                        }
                    }
                    while let Ok(reply) = replies.recv().await {
                        if this
                            .update_in(cx, |view, w, cx| {
                                let reason = view.draft.recheck(reply);
                                view.error = (!reason.is_empty()).then_some(reason);
                                platform_win::draft::mark(
                                    home::handle(w),
                                    view.draft.dirty(),
                                    false,
                                );
                                cx.notify();
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                    let _ = this.update_in(cx, |view, w, cx| {
                        view.draft.submitting = false;
                        view.error = Some(
                            pick(
                                "校对连接已结束，请取消后重试",
                                "Review connection closed. Cancel and try again.",
                                "校對連線已結束，請取消後重試",
                            )
                            .into(),
                        );
                        platform_win::draft::mark(home::handle(w), view.draft.dirty(), false);
                        cx.notify();
                    });
                })
                .detach();
                Proof {
                    focus,
                    editor,
                    submit,
                    list: ListState::new(draft.text.len(), ListAlignment::Top, px(80.)),
                    draft,
                    active: 0,
                    error: None,
                    invalid: false,
                    discard: false,
                }
            })
        });
        cx.spawn(async move |cx| {
            let Ok(window) = open.await else {
                return cx.update(|cx| cx.quit());
            };
            // A "hide all pins" request can arrive while the new process is
            // opening. Do not expose its text after the source has been hidden.
            let Ok(Some(hwnd)) = window.update(cx, |_, w, _| home::handle(w)) else {
                return cx.update(|cx| cx.quit());
            };
            if unsafe { IsWindowVisible(owner as HWND) } != 0 {
                unsafe {
                    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    SetForegroundWindow(hwnd);
                }
            }
        })
        .detach();
    });
}

struct Proof {
    focus: FocusHandle,
    editor: Entity<input::TextInput>,
    submit: async_channel::Sender<Submission>,
    list: ListState,
    draft: Draft,
    active: usize,
    error: Option<String>,
    invalid: bool,
    discard: bool,
}

#[derive(Clone, Copy)]
enum Button {
    All,
    None,
    Toggle,
    Reset,
    Todo,
    Review,
    Back,
    Send,
    Close,
    Discard,
    Continue,
}

impl Proof {
    fn capture(&mut self, cx: &mut Context<Self>) -> bool {
        let field = self.editor.read(cx);
        if field.composing() {
            return false;
        }
        let changed = self.draft.text[self.active] != field.query();
        let result = self.draft.change(self.active, field.query());
        if changed || self.invalid {
            self.error = result.err().map(str::to_owned);
            self.invalid = result.is_err();
            cx.notify();
        }
        result.is_ok()
    }

    fn can_close(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.draft.submitting {
            return false;
        }
        if self.draft.preview.is_none() && !self.capture(cx) && self.editor.read(cx).composing() {
            return false;
        }
        self.discard = self.draft.dirty() || self.invalid;
        if self.discard {
            w.focus(&self.focus, cx);
            cx.notify();
        }
        !self.discard
    }

    fn switch(&mut self, i: usize, toggle: bool, w: &mut Window, cx: &mut Context<Self>) {
        if i >= self.draft.text.len()
            || self.draft.preview.is_some()
            || self.discard
            || self.draft.submitting
            || !self.capture(cx)
        {
            return;
        }
        self.active = i;
        if toggle {
            self.draft.checked[i] = !self.draft.checked[i];
        }
        self.error = None;
        input::sync_text(&self.editor, &self.draft.text[i], w, cx);
        self.list.scroll_to_reveal_item(i);
        w.focus(&self.focus, cx);
        cx.notify();
    }

    fn offer(&mut self, request: Submission, w: &Window) {
        if let Err(error) = self.submit.try_send(request) {
            if let Submission::Translate(approved) = error.into_inner() {
                self.draft.preview = Some(approved);
            }
            self.error =
                Some(pick("无法提交选段", "Could not submit passages.", "無法提交選段").into());
        } else {
            self.draft.submitting = true;
            platform_win::draft::mark(home::handle(w), self.draft.dirty(), true);
        }
    }

    fn act(&mut self, action: Button, w: &mut Window, cx: &mut Context<Self>) {
        if self.draft.submitting || self.editor.read(cx).composing() {
            return;
        }
        self.error = None;
        match action {
            Button::Discard if self.discard => return w.remove_window(),
            Button::Continue => self.discard = false,
            Button::Close => {
                if self.can_close(w, cx) {
                    return w.remove_window();
                }
            }
            Button::Back => self.draft.preview = None,
            Button::Send if w.is_window_active() && !self.discard => {
                if let Some(approved) = self.draft.preview.take() {
                    self.offer(Submission::Translate(approved), w);
                }
            }
            _ if self.discard || self.draft.preview.is_some() => return,
            Button::Todo if w.is_window_active() && self.capture(cx) => {
                match self.draft.selection() {
                    Ok(selection) => self.offer(Submission::Todo(selection), w),
                    Err(message) => self.error = Some(message.into()),
                }
            }
            Button::All => self.draft.checked.fill(true),
            Button::None => self.draft.checked.fill(false),
            Button::Toggle => self.draft.checked[self.active] = !self.draft.checked[self.active],
            Button::Reset => {
                let text = self.draft.original[self.active].text.clone();
                input::sync_text(&self.editor, &text, w, cx);
                self.capture(cx);
            }
            Button::Review if self.capture(cx) => {
                if let Err(message) = self.draft.review() {
                    self.error = Some(message.into());
                } else {
                    w.focus(&self.focus, cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.editor.read(cx).composing() || self.draft.submitting {
            return;
        }
        let key = e.keystroke.key.as_str();
        if key == "escape" {
            let action = if self.discard {
                Button::Continue
            } else if self.draft.preview.is_some() {
                Button::Back
            } else {
                Button::Close
            };
            self.act(action, w, cx);
        } else if key == "tab" {
            if e.keystroke.modifiers.shift {
                w.focus_prev(cx);
            } else {
                w.focus_next(cx);
            }
        } else if self.focus.is_focused(w) && self.draft.preview.is_none() && !self.discard {
            match key {
                "down" => self.switch(self.active + 1, false, w, cx),
                "up" => self.switch(self.active.saturating_sub(1), false, w, cx),
                "space" => self.act(Button::Toggle, w, cx),
                "enter" => w.focus(&self.editor.focus_handle(cx), cx),
                _ => return,
            }
        } else {
            return;
        }
        w.prevent_default();
        cx.stop_propagation();
    }
}

mod view;
