use super::*;

const PAUSE: usize = 200;
const RESUME: usize = 201;
const RESELECT: usize = 202;
const SMOOTH: usize = 203;
const RATE: usize = 204;
const FREEZE: usize = 205;
const CLOSE: usize = 206;
const FOLLOW: usize = 207;
const LEAVE: u32 = 0x02a3;

impl Live {
    fn status(&self) -> String {
        let status = match self.state {
            State::Live if self.rate == FLUID => return format!("{} · {}", tr("实时 · 流畅"), self.title),
            State::Live => return format!("{} · {} fps · {}", tr("实时"), self.rate, self.title),
            State::Waiting => "等待源画面",
            State::Retry => "正在重新连接",
            State::Hidden => "源窗口不可见",
            State::Crop => "源窗口变小，选区暂不可用",
            State::Closed => "源窗口已关闭",
            State::Unavailable | State::Protected => "来源不可用",
            State::Locked => "屏幕已锁定",
            State::Paused => "已暂停",
            State::Static => "静态图",
        };
        let status = tr(status);
        if let Some(t) = self.last_time {
            format!(
                "{status} · {:02}:{:02}:{:02}",
                t.wHour, t.wMinute, t.wSecond
            )
        } else {
            status.into()
        }
    }
    fn actions(&self) -> impl Iterator<Item = (usize, &'static str)> {
        let can_resume = !self.blocked() && self.state != State::Closed;
        [
            (
                matches!(self.state, State::Waiting | State::Live | State::Retry),
                PAUSE,
                "暂停",
            ),
            (
                can_resume
                    && matches!(
                        self.state,
                        State::Hidden
                            | State::Crop
                            | State::Paused
                            | State::Retry
                            | State::Unavailable
                    ),
                RESUME,
                "继续／重试",
            ),
            (
                matches!(
                    self.state,
                    State::Closed | State::Protected | State::Crop | State::Unavailable
                ),
                RESELECT,
                "重新框选",
            ),
            (can_resume, SMOOTH, "流畅模式"),
            (
                can_resume,
                RATE,
                if self.rate == 5 { "1 fps" } else { "5 fps" },
            ),
            (!self.blocked(), FREEZE, "转为静态"),
            (true, CLOSE, "关闭"),
        ]
        .into_iter()
        .filter_map(|(show, id, text)| show.then_some((id, text)))
    }
}

pub(in crate::surface) fn menu(hwnd: HWND, menu: HMENU) {
    let item = |id: usize, label: &str, flags: u32| unsafe {
        AppendMenuW(menu, flags, id, wide(tr(label)).as_ptr());
    };
    if edit(hwnd, |l| {
        if l.state == State::Static {
            item(FOLLOW, "跟随窗口", MF_STRING);
            return;
        }
        let blocked = l.blocked() || l.state == State::Closed;
        let flags = if blocked { MF_GRAYED } else { MF_STRING };
        item(
            SMOOTH,
            "流畅模式",
            flags | if l.rate == FLUID { MF_CHECKED } else { 0 },
        );
        item(PAUSE, "暂停", if l.paused { MF_GRAYED } else { flags });
        item(RESUME, "继续／重试", flags);
        item(
            FREEZE,
            "转为静态",
            if l.blocked() || !l.ready {
                MF_GRAYED
            } else {
                MF_STRING
            },
        );
        item(CLOSE, "关闭", MF_STRING);
    })
    .is_none()
    {
        item(RESELECT, "重新框选", MF_STRING);
    }
}
pub(in crate::surface) fn command(hwnd: HWND, id: usize) {
    let Some(pin_id) = pin::interactive_id(hwnd) else {
        return;
    };
    if session::hidden(hwnd) {
        return;
    }
    if id == RESELECT {
        open_at(unsafe { GetWindow(hwnd, GW_OWNER) }, None);
        return;
    }
    if id == CLOSE {
        reannotate::close(hwnd);
        return;
    }
    if id == FREEZE {
        freeze(hwnd);
        return;
    }
    if !matches!(id, PAUSE | RESUME | FOLLOW | SMOOTH | RATE) {
        return;
    }
    let Some((source, active)) = edit(hwnd, |l| {
        (
            l.source,
            l.id == pin_id
                && !l.blocked()
                && l.state != State::Closed
                && (id == FOLLOW) == (l.state == State::Static),
        )
    }) else {
        return;
    };
    if !active {
        return;
    }
    if id != PAUSE && !room(hwnd) {
        notice(hwnd, "最多同时跟随两个窗口");
        return;
    }
    let mut next = pin_id;
    if id == FOLLOW {
        // Returning to live frames replaces the entire OCR result, including
        // the proofreader which owns any in-progress text corrections.
        if ocr::protect_proof(hwnd) {
            return;
        }
        if source.status().is_err() {
            notice(hwnd, "来源不可用，请重新框选");
            return;
        }
        ocr::close_text(hwnd);
        ocr::detach(hwnd);
        if pin::interactive_id(hwnd) != Some(pin_id) {
            return;
        }
        update(hwnd, |c| {
            c.editor.pin = pin::renew(&c.editor.pin);
            next = c.editor.pin.id;
            c.editor.recognition = Default::default();
        });
    }
    edit(hwnd, |l| {
        if l.id != pin_id {
            return;
        }
        l.id = next;
        l.paused = id == PAUSE;
        l.retries = 0;
        match id {
            SMOOTH => l.rate = FLUID,
            RATE => l.rate = if l.rate == 5 { 1 } else { 5 },
            _ => {}
        }
        l.stop(
            hwnd,
            if l.paused {
                State::Paused
            } else {
                State::Waiting
            },
        );
    });
    refresh(hwnd);
}

struct Panel {
    bounds: RECT,
    buttons: Vec<(RECT, usize, &'static str)>,
}
impl Panel {
    fn layout(hwnd: HWND, w: i32, l: &Live, interactive: bool) -> Self {
        let visible = interactive
            && (l.state != State::Live
                || l.hover
                || l.pressed.is_some()
                || unsafe { GetFocus() } == hwnd);
        let left = (w - 310).max(4);
        let right = (w - 4).max(left + 1);
        let mut buttons = Vec::new();
        let mut x = left + 4;
        let mut y = 25;
        if visible {
            for (id, text) in l.actions() {
                let width = match id {
                    PAUSE | CLOSE => pick(40, 55, 40),
                    RESUME => pick(78, 114, 78),
                    RATE => 46,
                    _ => pick(66, 80, 66),
                };
                if x > left + 4 && x + width > right - 4 {
                    x = left + 4;
                    y += 28;
                }
                let rect = RECT {
                    left: x,
                    top: y,
                    right: (x + width).min(right - 4),
                    bottom: y + 24,
                };
                buttons.push((rect, id, tr(text)));
                x += width + 4;
            }
        }
        Self {
            bounds: RECT {
                left,
                top: 4,
                right,
                bottom: y + if visible { 28 } else { 4 },
            },
            buttons,
        }
    }
    fn hit(&self, (x, y): Pt) -> Option<usize> {
        self.buttons
            .iter()
            .find(|(r, _, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
            .map(|(_, id, _)| *id)
    }
}

fn draw(dc: HDC, mut r: RECT, text: &str, align: u32, color: u32) {
    let mut text = wide(text);
    unsafe {
        SetTextColor(dc, color);
        DrawTextW(
            dc,
            text.as_mut_ptr(),
            -1,
            &mut r,
            align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
    }
}
pub(in crate::surface) fn paint(hwnd: HWND, dc: HDC, c: &Canvas) {
    SESSIONS.with_borrow(|all| {
        let Some(l) = all.get(&hwnd) else {
            return;
        };
        if l.state == State::Static || l.id != c.editor.pin.id {
            return;
        }
        unsafe {
            if l.blocked() || !l.ready {
                FillRect(
                    dc,
                    &RECT {
                        left: 0,
                        top: 0,
                        right: c.screen.w,
                        bottom: c.screen.h,
                    },
                    GetStockObject(BLACK_BRUSH),
                );
            }
            let panel = Panel::layout(hwnd, c.screen.w, l, c.pass.interactive());
            let old = SaveDC(dc);
            if old == 0 {
                return;
            }
            dib::select_caption_font(dc);
            SetBkMode(dc, TRANSPARENT as i32);
            SelectObject(dc, GetStockObject(DC_BRUSH));
            SelectObject(dc, GetStockObject(NULL_PEN));
            SetDCBrushColor(dc, 0x262120);
            let r = panel.bounds;
            RoundRect(dc, r.left, r.top, r.right, r.bottom, 10, 10);
            draw(
                dc,
                RECT {
                    left: r.left + 4,
                    top: 7,
                    right: r.right - 4,
                    bottom: 25,
                },
                &l.status(),
                DT_LEFT,
                0xffffff,
            );
            for (r, id, label) in panel.buttons {
                let selected = id == SMOOTH && l.rate == FLUID;
                SetDCBrushColor(
                    dc,
                    if l.pressed == Some(id) {
                        0xb88b54
                    } else if selected {
                        0x8e6124
                    } else {
                        0xefefef
                    },
                );
                RoundRect(dc, r.left, r.top, r.right, r.bottom, 4, 4);
                draw(
                    dc,
                    r,
                    label,
                    DT_CENTER,
                    if selected { 0xffffff } else { 0x202020 },
                );
            }
            RestoreDC(dc, old);
        }
    });
}

pub(super) fn event(hwnd: HWND, msg: u32, p: Pt) -> bool {
    if !matches!(
        msg,
        WM_MOUSEMOVE
            | WM_LBUTTONDOWN
            | WM_LBUTTONDBLCLK
            | WM_LBUTTONUP
            | WM_CAPTURECHANGED
            | WM_CANCELMODE
            | WM_SETFOCUS
            | WM_KILLFOCUS
            | LEAVE
    ) {
        return false;
    }
    let Some((id, hover, pressed)) = edit(hwnd, |l| (l.id, l.hover, l.pressed)) else {
        return false;
    };
    if matches!(
        msg,
        WM_CAPTURECHANGED | WM_CANCELMODE | WM_KILLFOCUS | WM_SETFOCUS | LEAVE
    ) {
        edit(hwnd, |l| {
            if msg == LEAVE {
                l.hover = false;
            }
            if matches!(msg, WM_CAPTURECHANGED | WM_CANCELMODE | WM_KILLFOCUS) {
                l.pressed = None;
            }
        });
        unsafe {
            InvalidateRect(hwnd, null_mut(), 0);
        }
        return false;
    }
    if msg == WM_MOUSEMOVE && hover {
        return pressed.is_some();
    }
    let Some(w) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        (c.pinned && c.editor.pin.id == id && c.pass.interactive()).then_some(c.screen.w)
    }) else {
        return false;
    };
    unsafe {
        if msg == WM_MOUSEMOVE {
            if edit(hwnd, |l| {
                if l.state == State::Static {
                    return false;
                }
                l.hover = true;
                true
            }) == Some(true)
            {
                TrackMouseEvent(&mut TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as _,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                });
                InvalidateRect(hwnd, null_mut(), 0);
            }
            return pressed.is_some();
        }
        let hit = edit(hwnd, |l| {
            if l.state == State::Static {
                return None;
            }
            Panel::layout(hwnd, w, l, true).hit(p)
        })
        .flatten();
        if msg == WM_LBUTTONUP {
            let Some(button) = pressed else {
                return false;
            };
            edit(hwnd, |l| l.pressed = None);
            let captured = GetCapture() == hwnd;
            if captured {
                ReleaseCapture();
            }
            InvalidateRect(hwnd, null_mut(), 0);
            if captured && hit == pressed && pin::interactive_id(hwnd) == Some(id) {
                let toggle = button == SMOOTH && edit(hwnd, |l| l.rate == FLUID) == Some(true);
                command(hwnd, if toggle { RATE } else { button });
            }
            return true;
        }
        if hit.is_some() && GetCapture().is_null() {
            SetCapture(hwnd);
            if GetCapture() == hwnd {
                edit(hwnd, |l| l.pressed = hit);
            }
            InvalidateRect(hwnd, null_mut(), 0);
            return true;
        }
    }
    false
}
