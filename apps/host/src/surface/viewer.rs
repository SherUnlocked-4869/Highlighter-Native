//! Read-only native viewer. Fit thumbnails and zoomed views are drawn straight
//! from their owners. Nothing here replaces or resizes the original pin.
use super::*;
mod controls;
mod layout;
use layout::{Layout, Transform};
use platform_win::appearance::{ToolbarTheme, colorref};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;

thread_local! {
    static CURRENT: RefCell<Option<(HWND,View)>> = const { RefCell::new(None) };
}

pub(super) fn active() -> bool {
    CURRENT.with_borrow(Option::is_some)
}

enum Content {
    Compare(Box<Canvas>),
    Review(controls::Panel),
}

struct View {
    base: Snapshot,
    content: Content,
    theme: ToolbarTheme,
    transform: Transform,
    swapped: bool,
    single: bool,
}

fn edit<T>(hwnd: HWND, f: impl FnOnce(&mut View) -> T) -> Option<T> {
    CURRENT.with_borrow_mut(|slot| {
        let (h, v) = slot.as_mut()?;
        (*h == hwnd).then(|| f(v))
    })
}

fn label(dc: HDC, mut rect: RECT, text: &str, color: u32) {
    unsafe {
        SetTextColor(dc, colorref(color));
        DrawTextW(
            dc,
            wide(text).as_ptr(),
            -1,
            &mut rect,
            DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
    }
}

fn fill(dc: HDC, r: Area, color: u32) {
    let rect = RECT {
        left: r.x,
        top: r.y,
        right: r.x + r.w,
        bottom: r.y + r.h,
    };
    unsafe {
        SetDCBrushColor(dc, colorref(color));
        FillRect(dc, &rect, GetStockObject(DC_BRUSH));
    }
}

fn preview(dc: HDC, dest: Area, image: &Snapshot) -> bool {
    let (w, h, bytes) = image.frame();
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: h as i32,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let lines = unsafe {
        StretchDIBits(
            dc,
            dest.x,
            dest.y,
            dest.w,
            dest.h,
            0,
            0,
            w as i32,
            h as i32,
            bytes.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        )
    };
    lines != 0 && lines != -1
}

impl View {
    fn ticket(&self) -> Option<controls::Ticket> {
        match &self.content {
            Content::Compare(_) => None,
            Content::Review(panel) => Some(panel.ticket.clone()),
        }
    }
    fn size(&self, latest: bool) -> Pt {
        if latest && let Content::Compare(current) = &self.content {
            let a = current.screen;
            (a.w, a.h)
        } else {
            let (w, h, _) = self.base.frame();
            (w as i32, h as i32)
        }
    }
    fn extent(&self) -> Pt {
        let (w, h) = self.size(false);
        let (x, y) = self.size(true);
        (w.max(x), h.max(y))
    }
    fn layout(&self, hwnd: HWND) -> Layout {
        let mut client = RECT::default();
        unsafe {
            GetClientRect(hwnd, &mut client);
        }
        let dpi = unsafe { GetDpiForWindow(hwnd) }.clamp(96, 384) as i32;
        let review = self.ticket().is_some();
        let dpi = if review {
            dpi.min((client.right * 96 / 600).max(96))
                .min((client.bottom * 96 / 270).max(96))
        } else {
            dpi
        };
        Layout::new(
            (client.right, client.bottom),
            dpi,
            !self.single && !review,
            if review { 124 } else { 46 },
        )
    }

    fn pane(&mut self, dc: HDC, l: Layout, pane: Area, latest: bool) -> bool {
        let (w, h) = self.size(latest);
        let dest = self.transform.place(pane, self.extent(), (w, h));
        let name = if let Content::Review(panel) = &self.content {
            panel.title()
        } else if latest {
            pick("本次重截", "Recaptured", "本次重截").into()
        } else {
            pick("原图", "Original", "原圖").into()
        };
        let r = RECT {
            left: pane.x + l.px(2),
            top: 0,
            right: pane.x + pane.w - l.px(2),
            bottom: pane.y,
        };
        label(dc, r, &format!("{name}    {w} × {h}"), self.theme.tones.ink);
        fill(dc, pane, self.theme.tones.rail);
        unsafe {
            let saved = SaveDC(dc);
            if saved == 0 {
                return false;
            }
            let clip = IntersectClipRect(dc, pane.x, pane.y, pane.x + pane.w, pane.y + pane.h);
            let ok = if clip == NULLREGION {
                true
            } else if clip == 0 {
                false
            } else if RectVisible(
                dc,
                &RECT {
                    left: dest.x,
                    top: dest.y,
                    right: dest.x + dest.w,
                    bottom: dest.y + dest.h,
                },
            ) == 0
            {
                // A partial invalidation can hit only the letterbox. GDI
                // reports zero scanlines when the image lies outside it.
                true
            } else {
                SetStretchBltMode(dc, if dest.w < w { HALFTONE } else { COLORONCOLOR });
                SetBrushOrgEx(dc, 0, 0, null_mut());
                if latest && let Content::Compare(current) = &self.content {
                    StretchBlt(
                        dc, dest.x, dest.y, dest.w, dest.h, current.dc, 0, 0, w, h, SRCCOPY,
                    ) != 0
                } else {
                    preview(dc, dest, &self.base)
                }
            };
            RestoreDC(dc, saved);
            ok
        }
    }

    fn draw(&mut self, hwnd: HWND, dc: HDC) -> bool {
        let l = self.layout(hwnd);
        let t = self.theme.tones;
        fill(
            dc,
            Area {
                x: 0,
                y: 0,
                w: l.size.0,
                h: l.size.1,
            },
            t.canvas,
        );
        editor::select_toolbar_font(dc, l.dpi);
        unsafe {
            SetBkMode(dc, TRANSPARENT as i32);
        }
        let ok = self.pane(dc, l, l.first, self.swapped)
            && l.second.is_none_or(|r| self.pane(dc, l, r, !self.swapped));
        let zoom = (self.transform.scale(l.first, self.extent()) * 100.0).round();
        if let Content::Review(panel) = &mut self.content {
            panel.draw(dc, l, self.theme, ok, zoom);
            return ok;
        }
        let guide = pick(
            "滚轮缩放 · 拖动平移 · 按住空格切换 · Tab 单图/并排 · 0 适应 · Esc 关闭",
            "Wheel zoom · Drag to pan · Hold Space to swap · Tab single/pair · 0 fit · Esc close",
            "滾輪縮放 · 拖動平移 · 按住空格切換 · Tab 單圖/並排 · 0 適應 · Esc 關閉",
        );
        label(
            dc,
            RECT {
                left: 0,
                top: l.first.y + l.first.h,
                right: l.size.0,
                bottom: l.size.1,
            },
            &format!("{zoom}%     {guide}"),
            t.secondary,
        );
        ok
    }

    fn zoom(&mut self, hwnd: HWND, point: Option<Pt>, delta: i32) {
        let l = self.layout(hwnd);
        let pivot = point.and_then(|p| l.center_offset(p)).unwrap_or_default();
        self.transform.change(l, self.extent(), pivot, delta);
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let p = (lp as i16 as i32, (lp >> 16) as i16 as i32);
    if edit(hwnd, |v| v.ticket()).flatten().is_some() && controls::event(hwnd, msg, wp, lp, p) {
        return 0;
    }
    unsafe {
        match msg {
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let saved = SaveDC(dc);
                let ok = edit(hwnd, |v| saved != 0 && v.draw(hwnd, dc));
                if saved != 0 {
                    RestoreDC(dc, saved);
                }
                EndPaint(hwnd, &ps);
                if ok == Some(false) {
                    PostMessageW(hwnd, WM_CLOSE, 0, 0);
                    crate::tools::surface_notice(pick(
                        "预览绘制失败",
                        "Preview failed",
                        "預覽繪製失敗",
                    ));
                }
                return 0;
            }
            WM_SIZE => (),
            WM_DPICHANGED => {
                if let Some(r) = (lp as *const RECT).as_ref() {
                    SetWindowPos(
                        hwnd,
                        null_mut(),
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOACTIVATE | SWP_NOZORDER,
                    );
                }
            }
            WM_MOUSEWHEEL => {
                let mut pos = POINT { x: p.0, y: p.1 };
                if ScreenToClient(hwnd, &mut pos) != 0 {
                    edit(hwnd, |v| {
                        v.zoom(hwnd, Some((pos.x, pos.y)), (wp >> 16) as i16 as i32)
                    });
                }
            }
            WM_LBUTTONDOWN => {
                if edit(hwnd, |v| {
                    if v.layout(hwnd).center_offset(p).is_some() {
                        v.transform.press(Some(p));
                        return true;
                    }
                    false
                }) == Some(true)
                {
                    SetCapture(hwnd);
                }
            }
            WM_MOUSEMOVE if GetCapture() == hwnd => {
                edit(hwnd, |v| {
                    v.transform.drag(p, v.layout(hwnd).first, v.extent())
                });
            }
            WM_LBUTTONUP if GetCapture() == hwnd => {
                ReleaseCapture();
            }
            WM_CAPTURECHANGED | WM_CANCELMODE | WM_KILLFOCUS => {
                edit(hwnd, |v| {
                    v.transform.press(None);
                    v.swapped = false;
                });
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
            }
            WM_KEYDOWN if wp == VK_ESCAPE as usize => {
                DestroyWindow(hwnd);
                return 0;
            }
            WM_KEYDOWN => {
                edit(hwnd, |v| match wp as u16 {
                    VK_SPACE => v.swapped = true,
                    VK_TAB if lp & (1 << 30) == 0 => v.single = !v.single,
                    VK_OEM_PLUS | VK_ADD => v.zoom(hwnd, None, WHEEL_DELTA as i32),
                    VK_OEM_MINUS | VK_SUBTRACT => v.zoom(hwnd, None, -(WHEEL_DELTA as i32)),
                    VK_0 | VK_NUMPAD0 => v.transform = Transform::default(),
                    _ => (),
                });
            }
            WM_KEYUP if wp == VK_SPACE as usize => {
                edit(hwnd, |v| v.swapped = false);
            }
            WM_NCDESTROY => {
                let old = CURRENT.with_borrow_mut(|slot| {
                    (slot.as_ref()?.0 == hwnd).then(|| slot.take()).flatten()
                });
                if let Some(ticket) = old.as_ref().and_then(|(_, v)| v.ticket())
                    && ticket.same_owner()
                {
                    EnableWindow(ticket.source(), 1);
                }
                drop(old);
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        InvalidateRect(hwnd, null_mut(), 0);
    }
    0
}

pub(super) fn compare(owner: HWND, screen: Area, before: Snapshot, latest: Canvas) -> bool {
    let view = View {
        base: before,
        content: Content::Compare(Box::new(latest)),
        theme: ToolbarTheme::load(),
        transform: Transform::default(),
        swapped: false,
        single: false,
    };
    open(
        owner,
        screen,
        view,
        pick("贴图对比", "Compare captures", "貼圖對比"),
    )
}

pub(super) fn review(screen: Area, ticket: share::Ticket, image: Snapshot) -> bool {
    let view = View {
        base: image,
        content: Content::Review(controls::Panel::new(ticket)),
        theme: ToolbarTheme::load(),
        transform: Transform::default(),
        swapped: false,
        single: true,
    };
    open(
        ticket.source,
        screen,
        view,
        pick("分享前复核", "Review before sharing", "分享前複核"),
    )
}

pub(super) fn document(screen: Area, review: convert::Review, image: Snapshot) -> bool {
    let owner = review.source;
    let view = View {
        base: image,
        content: Content::Review(controls::Panel::document(review)),
        theme: ToolbarTheme::load(),
        transform: Transform::default(),
        swapped: false,
        single: true,
    };
    open(owner, screen, view, tr("图片转文档"))
}

fn open(owner: HWND, screen: Area, view: View, title: &str) -> bool {
    if active() || owner.is_null() {
        return false;
    }
    unsafe {
        let point = POINT {
            x: screen.x + screen.w / 2,
            y: screen.y + screen.h / 2,
        };
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return false;
        }
        let r = info.rcWork;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let instance = GetModuleHandleW(null_mut());
        let class = w!("Highlighter.Native.ImageReview");
        RegisterClassW(&WNDCLASSW {
            hInstance: instance,
            lpszClassName: class,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpfnWndProc: Some(procedure),
            ..Default::default()
        });
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST,
            class,
            wide(title).as_ptr(),
            WS_OVERLAPPEDWINDOW & !WS_MINIMIZEBOX,
            r.left + w / 16,
            r.top + h / 16,
            w * 7 / 8,
            h * 7 / 8,
            owner,
            null_mut(),
            instance,
            null_mut(),
        );
        if hwnd.is_null() {
            return false;
        }
        if active() {
            DestroyWindow(hwnd);
            return false;
        }
        let review = view.ticket();
        if let Some(ticket) = &review
            && (!ticket.current() || !session::foreground(owner) || IsWindowEnabled(owner) == 0)
        {
            DestroyWindow(hwnd);
            return false;
        }
        CURRENT.with_borrow_mut(|slot| *slot = Some((hwnd, view)));
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        if let Some(ticket) = review {
            SetFocus(hwnd);
            if !pin::focused(hwnd) || !ticket.current() {
                if edit(hwnd, |_| ()).is_some() {
                    DestroyWindow(hwnd);
                }
                return false;
            }
            EnableWindow(owner, 0);
            if IsWindowEnabled(owner) != 0 || !ticket.current() || edit(hwnd, |_| ()).is_none() {
                if edit(hwnd, |_| ()).is_some() {
                    DestroyWindow(hwnd);
                }
                return false;
            }
        }
        UpdateWindow(hwnd);
        edit(hwnd, |_| ()).is_some()
    }
}

#[cfg(test)]
#[test]
fn offscreen_original_and_new_have_matching_orientation_and_isolated_pixels() {
    let a = Area {
        x: 0,
        y: 0,
        w: 8,
        h: 4,
    };
    let mut src = Canvas::allocate_dib(a, BitmapSource::Fill(0)).unwrap();
    src.pinned = true;
    src.selection = a;
    let latest = Canvas::allocate_dib(a, BitmapSource::Fill(0)).unwrap();
    unsafe {
        SetPixel(src.dc, 2, 0, 0x112233);
        SetPixel(src.dc, 2, 3, 0xabcdef);
        SetPixel(latest.dc, 2, 0, 0x334455);
    }
    let base = Snapshot::region(&src, a).unwrap();
    let mut view = View {
        base,
        content: Content::Compare(Box::new(latest)),
        theme: ToolbarTheme::default(),
        transform: Transform::default(),
        swapped: false,
        single: false,
    };
    let l = Layout::new((200, 166), 96, true, 46);
    let dst = Canvas::allocate_dib(
        Area {
            w: 200,
            h: 166,
            ..a
        },
        BitmapSource::Fill(0),
    )
    .unwrap();
    let p = l.first;
    let x = p.x + (p.w - 8) / 2;
    let y = p.y + (p.h - 4) / 2;
    assert!(view.pane(dst.dc, l, p, false));
    assert_eq!(unsafe { GetPixel(dst.dc, x + 2, y) }, 0x112233);
    assert_eq!(unsafe { GetPixel(dst.dc, x + 2, y + 3) }, 0xabcdef);
    assert!(view.pane(dst.dc, l, p, true));
    assert_eq!(unsafe { GetPixel(dst.dc, x + 2, y) }, 0x334455);
    assert_eq!(unsafe { GetPixel(src.dc, 2, 0) }, 0x112233);
    assert_eq!(
        view.base.frame(),
        Snapshot::region(&src, a).unwrap().frame()
    );
}
