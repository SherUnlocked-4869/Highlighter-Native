//! Pasting is initiated only by an explicit panel action. Never send keys
//! while the panel, a different process, or another control has focus.
mod feedback;
use super::*;
use platform_win::{paste::Destination, selection::Target};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub(super) const COPIED: &str = "已复制，无法自动粘贴。请在目标输入框手动粘贴。";
pub(super) const CANCELLED: &str = "粘贴已取消：剪贴板内容已变化，请重新选择记录。";
pub(super) const SENT: &str = "已发送粘贴，请在目标应用查看。";

// A selection may precede the first copy. Pasting always follows a publish.
fn current_paste_target() -> Option<Target> {
    Target::current().filter(|target| target.sequence != 0)
}

fn dispatch(destination: Destination, receipt: &native::Published) -> &'static str {
    let held = |key: u16| unsafe { GetAsyncKeyState(key as i32) < 0 };
    if [VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN, VK_V]
        .into_iter()
        .any(held)
    {
        return COPIED;
    }
    let key = |vk, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let input = [
        key(VK_CONTROL, 0),
        key(VK_V, 0),
        key(VK_V, KEYEVENTF_KEYUP),
        key(VK_CONTROL, KEYEVENTF_KEYUP),
    ];
    let keys = if held(VK_CONTROL) {
        &input[1..3]
    } else {
        &input[..]
    };
    if !destination.valid()
        || !current_paste_target().is_some_and(|t| {
            t.window == destination.window
                && t.focus == destination.focus
                && t.thread == destination.thread
                && t.pid == destination.pid
        })
    {
        return COPIED;
    }
    if !receipt.current() {
        return CANCELLED;
    }
    let sent = unsafe { SendInput(keys.len() as u32, keys.as_ptr(), size_of::<INPUT>() as i32) };
    if sent == keys.len() as u32 {
        SENT
    } else {
        COPIED
    }
}

impl Panel {
    // Hide queries and selection immediately. Only reusable image tiles survive
    // for the configured grace period. The opted-in listener stays attached.
    pub(super) fn schedule_release(&mut self, cx: &mut Context<Self>) {
        self.release_task.take();
        let delay = self.history.storage.release_ms;
        if delay == 0 {
            self.release_cache(cx);
        } else if self.history.has_thumbnails() {
            self.release_task = Some(cx.spawn(async move |panel, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(delay.into()))
                    .await;
                let _ = panel.update(cx, |this, cx| {
                    if this.parked {
                        this.release_cache(cx);
                    }
                });
            }));
        }
    }
    fn release_cache(&mut self, cx: &mut Context<Self>) {
        self.history.release_thumbnails();
        for image in self.history.retired.drain(..) {
            cx.drop_image(image, None);
        }
    }
    pub(super) fn hide(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.scope_picker.close();
        self.drop_merge();
        self.invalidate_intent();
        self.confirming = false;
        self.detail_scroll = None;
        if self.preview {
            self.preview = false;
            self.sync_preview(cx);
        }
        if self.session
            && let Some(hwnd) = home::handle(w)
        {
            if !std::mem::replace(&mut self.parked, true) {
                self.schedule_release(cx);
                // The original panel starts a new search on each opening.
                // Leave the history, filters, listener and archive intact.
                self.query = String::new();
                self.scan = search::Scan::default();
                self.search.update(cx, |input, cx| {
                    if !input.query().is_empty() || input.composing() {
                        input.replace_all("", w, cx);
                    }
                });
                self.rows = Rc::default();
                self.selected = None;
                self.recent = None;
                self.more = false;
                self.limit = grid::PAGE;
                self.grid = grid::Grid::new(w);
                self.list = Self::history_list(cx);
                cx.notify();
            }
            Destination::clear(hwnd);
            unsafe {
                ShowWindow(hwnd, SW_HIDE);
            }
        } else {
            w.remove_window();
        }
    }

    pub(super) fn paste(
        &mut self,
        receipt: native::Published,
        origin: Option<Destination>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.status = COPIED;
        let Some(panel) = home::handle(w) else { return };
        let Some(dest) = origin.filter(|d| self.session && Some(*d) == Destination::get(panel))
        else {
            return;
        };
        if !receipt.current() {
            self.status = CANCELLED;
            return;
        }
        let window = dest.window as HWND;
        if unsafe { GetForegroundWindow() != panel } {
            return;
        }
        let restoring = unsafe { SetForegroundWindow(window) != 0 };
        self.hide(w, cx);
        // A cross-thread activation can complete after SetForegroundWindow.
        // Wait only for this single handoff, abandoning it on any other switch.
        let start = Instant::now();
        let panel = panel as usize;
        let presentation = self.presentation;
        self.publishing = true;
        cx.spawn_in(w, async move |this, cx| {
            let result = loop {
                if !restoring
                    || !this
                        .read_with(cx, |this, _| {
                            this.presentation == presentation
                                && this.parked
                                && this.options & prefs::ENABLED != 0
                        })
                        .unwrap_or(false)
                {
                    break COPIED;
                }
                let active = unsafe { GetForegroundWindow() } as usize;
                if !receipt.current() {
                    break CANCELLED;
                }
                if start.elapsed() >= Duration::from_millis(220) {
                    break COPIED;
                }
                if active == dest.window {
                    if let Some(now) = current_paste_target() {
                        if now.focus != dest.focus {
                            break COPIED;
                        }
                        break dispatch(dest, &receipt);
                    }
                } else if active != 0 && active != panel {
                    break COPIED;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(12))
                    .await;
            };
            let _ = this.update_in(cx, |this, w, cx| {
                this.publishing = false;
                if this.presentation == presentation && this.parked {
                    this.status = result;
                    if result != SENT
                        && this.session
                        && this.options & prefs::ENABLED != 0
                        && let Some(hwnd) = home::handle(w)
                        && let Some(mut popup) =
                            feedback::Popup::show(hwnd, result == CANCELLED, this.nav.palette)
                    {
                        // Owned by this presentation, immediately retired on
                        // reopening. Only the two-pixel countdown is animated.
                        this.paste_feedback = Some(cx.spawn(async move |_, cx| {
                            let start = Instant::now();
                            while start.elapsed() < Duration::from_millis(feedback::DURATION.into()) {
                                cx.background_executor()
                                    .timer(Duration::from_millis(80))
                                    .await;
                                popup.remaining(
                                    feedback::DURATION.saturating_sub(start.elapsed().as_millis() as u32),
                                );
                            }
                        }));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
