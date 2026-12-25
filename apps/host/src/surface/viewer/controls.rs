//! Confirmation is bound to the displayed snapshot. Enter alone, an old
//! mouse release, a failed paint or a background window cannot confirm.
use super::*;
use share::Scan;
use std::rc::Rc;

#[derive(Clone)]
pub(super) enum Ticket {
    Copy(share::Ticket),
    Document(Rc<convert::Review>),
}
impl Ticket {
    pub(super) fn source(&self) -> HWND {
        match self {
            Self::Copy(t) => t.source,
            Self::Document(t) => t.source,
        }
    }
    pub(super) fn same_owner(&self) -> bool {
        match self {
            Self::Copy(t) => t.same_owner(),
            Self::Document(t) => t.same_owner(),
        }
    }
    pub(super) fn current(&self) -> bool {
        match self {
            Self::Copy(t) => t.current(),
            Self::Document(t) => t.current(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Command {
    Mask,
    Cancel,
    Copy,
}

pub(super) struct Panel {
    pub(super) ticket: Ticket,
    pressed: Option<Command>,
    painted: bool,
    publishing: bool,
    clipped: bool,
}

impl Panel {
    pub(super) fn new(ticket: share::Ticket) -> Self {
        Self::with_ticket(Ticket::Copy(ticket))
    }

    pub(super) fn document(review: convert::Review) -> Self {
        Self::with_ticket(Ticket::Document(Rc::new(review)))
    }

    fn with_ticket(ticket: Ticket) -> Self {
        Self {
            ticket,
            pressed: None,
            painted: false,
            publishing: false,
            clipped: false,
        }
    }

    pub(super) fn title(&self) -> String {
        let scan = match &self.ticket {
            Ticket::Copy(ticket) => ticket.scan,
            Ticket::Document(r) => return format!("{} · {}", tr("待发送图片"), r.format()),
        };
        match scan {
            Scan::Applied(n) => platform_win::tr_format!(
                "本地识别已遮挡 {} 处，仍可能遗漏",
                "Covered {} matches locally. Check for omissions.",
                "本機辨識已遮擋 {} 處，仍可能遺漏",
                n
            ),
            Scan::NoMatches => pick(
                "未发现匹配，请人工检查",
                "No matches. Check the image manually.",
                "未發現符合項目，請人工檢查",
            )
            .into(),
            Scan::Manual => pick(
                "自动遮挡未完成，请人工检查",
                "Automatic redaction incomplete. Check manually.",
                "自動遮擋未完成，請人工檢查",
            )
            .into(),
        }
    }

    fn release(&mut self, l: Layout, p: Pt) -> Option<Command> {
        let pressed = self.pressed.take()?;
        (self.painted && !self.publishing && Some(pressed) == hit(l, p)).then_some(pressed)
    }

    pub(super) fn draw(&mut self, dc: HDC, l: Layout, theme: ToolbarTheme, ok: bool, zoom: f64) {
        let t = theme.tones;
        let row = |line| RECT {
            left: l.px(4),
            right: l.size.0 - l.px(4),
            top: l.first.y + l.first.h + l.px(4 + line * 22),
            bottom: l.first.y + l.first.h + l.px(26 + line * 22),
        };
        self.painted = ok && fits(l);
        if !fits(l) {
            label(
                dc,
                row(0),
                pick(
                    "请放大窗口后复核",
                    "Enlarge this window to review",
                    "請放大視窗後複核",
                ),
                t.danger,
            );
            return;
        }
        if let Ticket::Document(r) = &self.ticket {
            let model = format!("{} · {}", r.target.name, r.target.model);
            let addr = r.target.document_address();
            label(dc, row(0), &model, t.ink);
            label(dc, row(1), &addr, t.secondary);
            label(
                dc,
                row(2),
                pick(
                    "仅保留马赛克和遮挡，普通画笔与矩形不随图发送。可能计费。",
                    "Only masks and mosaic remain. Ink and boxes are omitted. Charges may apply.",
                    "僅保留馬賽克和遮擋，普通畫筆與矩形不隨圖傳送。可能計費。",
                ),
                t.warning,
            );
            self.clipped = [model, addr].iter().any(|s| {
                let text = wide(s);
                let mut size = SIZE::default();
                (unsafe {
                    GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32 - 1, &mut size) == 0
                }) || size.cx > l.size.0 - l.px(10)
            });
        } else {
            label(
                dc,
                row(0),
                pick(
                    "只复制这张合成图，不自动保存、不入图库、不发送",
                    "Copies only this flattened image. No auto-save, gallery entry or upload.",
                    "只複製這張合成圖，不自動儲存、不加入圖庫、不傳送",
                ),
                t.ink,
            );
            label(
                dc,
                row(1),
                pick(
                    "请求 Windows 跳过历史与同步，旧历史保留，其他应用仍可读取",
                    "Asks Windows to skip history and sync. Old history remains. Other apps can read it.",
                    "要求 Windows 跳過歷史與同步，舊歷史保留，其他應用程式仍可讀取",
                ),
                t.warning,
            );
            let guide = pick(
                "滚轮缩放 · 拖动平移 · 0 适应",
                "Wheel to zoom · Drag to pan · 0 to fit",
                "滾輪縮放 · 拖動平移 · 0 適應",
            );
            label(dc, row(2), &format!("{zoom}%     {guide}"), t.secondary);
        }
        for (command, r) in buttons(l) {
            let style = theme.button(
                command == Command::Copy,
                false,
                false,
                self.pressed == Some(command),
                !self.painted,
            );
            let rect = RECT {
                left: r.x,
                top: r.y,
                right: r.x + r.w,
                bottom: r.y + r.h,
            };
            editor::round(
                dc,
                rect,
                colorref(style.fill),
                colorref(style.edge),
                l.px(12),
            );
            let text = match command {
                Command::Mask => pick("继续遮挡  F5", "Redact  F5", "繼續遮擋  F5"),
                Command::Cancel => pick("取消  Esc", "Cancel  Esc", "取消  Esc"),
                Command::Copy if matches!(self.ticket, Ticket::Document(_)) => pick(
                    "确认发送  Ctrl+Enter",
                    "Send  Ctrl+Enter",
                    "確認傳送  Ctrl+Enter",
                ),
                Command::Copy => pick(
                    "确认复制  Ctrl+Enter",
                    "Copy  Ctrl+Enter",
                    "確認複製  Ctrl+Enter",
                ),
            };
            label(dc, rect, text, style.ink);
        }
    }
}

fn fits(l: Layout) -> bool {
    l.size.0 >= l.px(560) && l.first.h >= l.px(70)
}

fn buttons(l: Layout) -> [(Command, Area); 3] {
    let x = (l.size.0 - l.px(456)) / 2;
    let button = |start, width| Area {
        x: x + l.px(start),
        y: l.size.1 - l.px(48),
        w: l.px(width),
        h: l.px(34),
    };
    [
        (Command::Mask, button(0, 128)),
        (Command::Cancel, button(138, 118)),
        (Command::Copy, button(266, 190)),
    ]
}

fn hit(l: Layout, p: Pt) -> Option<Command> {
    if !fits(l) {
        return None;
    }
    buttons(l)
        .into_iter()
        .find(|(_, r)| layout::inside(*r, p))
        .map(|v| v.0)
}

fn invoke(hwnd: HWND, action: Command) {
    if !pin::focused(hwnd) || !unsafe { GetCapture() }.is_null() {
        return;
    }
    let Some((ticket, payload, clipped)) = edit(hwnd, |v| {
        let Content::Review(panel) = &mut v.content else {
            return None;
        };
        if panel.publishing {
            return None;
        }
        let packed = if action == Command::Copy {
            if !panel.painted {
                return None;
            }
            panel.publishing = true;
            if matches!(&panel.ticket, Ticket::Copy(_)) {
                dib::Packed::pack_ref(&v.base)
            } else {
                None
            }
        } else {
            None
        };
        Some((panel.ticket.clone(), packed, panel.clipped))
    })
    .flatten() else {
        return;
    };
    if let Ticket::Document(review) = &ticket
        && action == Command::Copy
    {
        if clipped {
            let message = format!(
                "{} · {}\n{}\n\n{}",
                review.target.name,
                review.target.model,
                review.target.document_address(),
                tr("确认发送这张图片？")
            );
            if unsafe {
                MessageBoxW(
                    hwnd,
                    wide(&message).as_ptr(),
                    wide(tr("图片转文档")).as_ptr(),
                    MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
                )
            } != IDYES
            {
                edit(hwnd, |view| {
                    if let Content::Review(panel) = &mut view.content {
                        panel.publishing = false;
                    }
                });
                return;
            }
        }
        send_document(hwnd, review);
        return;
    }
    let result = if action == Command::Copy {
        payload
            .ok_or("未复制，无法生成图片")
            .and_then(|data| match ticket {
                Ticket::Copy(t) => t.publish(hwnd, data),
                _ => unreachable!(),
            })
    } else {
        Ok(())
    };
    // Releasing ownership and closing windows can re-enter both procedures.
    if edit(hwnd, |v| {
        v.ticket().is_some_and(|t| t.source() == ticket.source())
    }) == Some(true)
    {
        unsafe {
            DestroyWindow(hwnd);
        }
    }
    if action == Command::Copy {
        if let Ticket::Copy(t) = ticket {
            t.finish(result);
        }
    } else if ticket.same_owner() {
        unsafe {
            SetForegroundWindow(ticket.source());
            SetFocus(ticket.source());
        }
        if action == Command::Mask && ticket.current() {
            execute(ticket.source(), Action::Pick(Tool::Mask));
        }
    }
}

fn send_document(hwnd: HWND, review: &Rc<convert::Review>) {
    // Transfer the already displayed pixels, never re-render a different crop.
    // Take ownership before enabling the source: Win32 can re-enter this code.
    let valid = review.current()
        && pin::focused(hwnd)
        && unsafe {
            GetWindow(hwnd, GW_OWNER) == review.source && IsWindowVisible(review.source) != 0
        };
    let view = CURRENT.with_borrow_mut(|slot| {
        let (owner, v) = slot.as_ref()?;
        if *owner != hwnd
            || !matches!(v.ticket(), Some(Ticket::Document(t)) if Rc::ptr_eq(&t, review))
        {
            return None;
        }
        slot.take().map(|(_, v)| v)
    });
    let Some(view) = view else { return };
    unsafe {
        if review.same_owner() {
            EnableWindow(review.source, 1);
        }
        DestroyWindow(hwnd);
        if valid && review.current() {
            SetForegroundWindow(review.source);
            SetFocus(review.source);
            review.send(view.base);
        }
    }
}

fn shortcut(wp: usize, lp: isize, ctrl: bool, shift: bool) -> Option<Command> {
    match wp as u16 {
        VK_RETURN if first_press(lp) && ctrl && !shift => Some(Command::Copy),
        VK_F5 if first_press(lp) && !ctrl && !shift => Some(Command::Mask),
        VK_ESCAPE if first_press(lp) => Some(Command::Cancel),
        _ => None,
    }
}

pub(super) fn event(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, p: Pt) -> bool {
    match msg {
        WM_CLOSE if pin::focused(hwnd) && unsafe { GetCapture() }.is_null() => {
            invoke(hwnd, Command::Cancel);
            true
        }
        WM_KEYDOWN => {
            let held = |key| unsafe { GetKeyState(key as i32) < 0 };
            if let Some(cmd) = shortcut(wp, lp, held(VK_CONTROL), held(VK_SHIFT)) {
                invoke(hwnd, cmd);
                return true;
            }
            matches!(wp as u16, VK_SPACE | VK_TAB | VK_RETURN | VK_ESCAPE | VK_F5)
        }
        WM_LBUTTONDOWN => {
            let pressed = edit(hwnd, |v| {
                let l = v.layout(hwnd);
                let Content::Review(panel) = &mut v.content else {
                    return false;
                };
                panel.pressed = if panel.painted { hit(l, p) } else { None };
                panel.pressed.is_some()
            }) == Some(true);
            if pressed {
                unsafe {
                    SetCapture(hwnd);
                    InvalidateRect(hwnd, null_mut(), 0);
                }
            }
            pressed
        }
        WM_LBUTTONUP if unsafe { GetCapture() } == hwnd => {
            let cmd = edit(hwnd, |v| {
                let l = v.layout(hwnd);
                let Content::Review(panel) = &mut v.content else {
                    return None;
                };
                panel.release(l, p)
            })
            .flatten();
            if let Some(cmd) = cmd {
                unsafe {
                    ReleaseCapture();
                }
                invoke(hwnd, cmd);
                return true;
            }
            false
        }
        WM_CAPTURECHANGED | WM_KILLFOCUS | WM_CANCELMODE | WM_DPICHANGED | WM_SIZE => {
            edit(hwnd, |v| {
                if let Content::Review(panel) = &mut v.content {
                    panel.pressed = None;
                    if matches!(msg, WM_SIZE | WM_DPICHANGED) {
                        panel.painted = false;
                    }
                }
            });
            false
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_enter_alone_repetition_or_modifier_change_can_share() {
        let enter = VK_RETURN as usize;
        assert_eq!(shortcut(enter, 0, true, false), Some(Command::Copy));
        assert_eq!(shortcut(enter, 0, false, false), None);
        assert_eq!(shortcut(enter, 0, true, true), None);
        assert_eq!(shortcut(enter, 1 << 30, true, false), None);
        assert_eq!(
            shortcut(VK_F5 as usize, 0, false, false),
            Some(Command::Mask)
        );
        assert_eq!(
            shortcut(VK_ESCAPE as usize, 0, false, false),
            Some(Command::Cancel)
        );
    }

    #[test]
    fn action_requires_full_layout_successful_paint_and_matching_release() {
        let c = Canvas::allocate_dib(
            Area {
                x: 0,
                y: 0,
                w: 4,
                h: 4,
            },
            BitmapSource::Fill(3),
        )
        .unwrap();
        let mut panel = Panel::new(share::test_ticket(&c));
        for dpi in [96, 120, 144, 192, 240] {
            let l = Layout::new((648 * dpi / 96, 360 * dpi / 96), dpi, false, 124);
            let small = Layout::new((300, 220), dpi, false, 124);
            assert!(!fits(small));
            assert!(fits(l));
            for (cmd, r) in buttons(l) {
                let center = (r.x + r.w / 2, r.y + r.h / 2);
                assert_eq!(hit(l, center), Some(cmd));
                assert_eq!(hit(small, center), None);
                assert!(r.y > l.first.y + l.first.h + l.px(69));
                assert!(r.x + r.w < l.size.0 && r.y + r.h < l.size.1);
                panel.painted = false;
                panel.pressed = Some(cmd);
                assert_eq!(panel.release(l, center), None);
                panel.painted = true;
                assert_eq!(panel.release(l, center), None);
                panel.pressed = Some(cmd);
                assert_eq!(panel.release(l, (0, 0)), None);
                panel.pressed = Some(cmd);
                assert_eq!(panel.release(l, center), Some(cmd));
                assert_eq!(panel.release(l, center), None);
            }
        }
    }
}
