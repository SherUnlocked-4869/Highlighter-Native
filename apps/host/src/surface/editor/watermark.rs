//! The non-modal panel is a child of the capture window. Only its preview
//! is part of the scene. Native text controls provide IME, selection and paste.
use super::*;
use crate::settings::watermark::Watermark;
use windows_sys::Win32::UI::{
    Controls::{EM_SETCUEBANNER, EM_SETLIMITTEXT, EM_SETSEL, WM_MOUSELEAVE},
    Shell::{DefSubclassProc, SetWindowSubclass},
};
mod paint_panel;
const CLASS: *const u16 = w!("Highlighter.Native.Watermark");
const PANEL: i32 = 4700;
const WIDTH: i32 = 252;
const HEIGHT: i32 = 288;
const TEXT: u8 = 1;
const DATE: u8 = 2;
const OPACITY: u8 = 3;
const COLOR: u8 = 4;
const SPACING: u8 = 5;
const SIZE: u8 = 6;
const ANGLE: u8 = 7;
const CANCEL: u8 = 8;
const APPLY: u8 = 9;
const ROWS: [i32; 7] = [12, 46, 74, 104, 136, 166, 200];

#[derive(Clone, Copy, Default)]
pub(super) struct Controls {
    focus: u8,
    pressed: u8,
    hover: u8,
}

#[derive(Clone, Copy)]
struct Scale(i32);
impl Scale {
    fn for_window(panel: HWND) -> Self {
        let mut r = RECT::default();
        unsafe {
            GetClientRect(panel, &mut r);
        }
        Self(r.right.max(1))
    }
    fn px(self, dip: i32) -> i32 {
        (dip * self.0 + WIDTH / 2) / WIDTH
    }
    fn dip(self, px: i32) -> i32 {
        (px * WIDTH).div_euclid(self.0)
    }
    fn rect(self, x: i32, y: i32, w: i32, h: i32) -> RECT {
        RECT {
            left: self.px(x),
            top: self.px(y),
            right: self.px(x + w),
            bottom: self.px(y + h),
        }
    }
}

pub(in crate::surface) fn bounds(c: &Canvas) -> Option<Area> {
    if c.pinned
        || !c.editing
        || c.editor.tool != Tool::Watermark
        || c.output_panel.is_some()
        || c.editor.palette.is_some()
        || c.editor.chooser.is_some()
        || c.editor.adjusting.is_some()
        || c.editor.hide_tools
    {
        return None;
    }
    let bar = c.strip_bounds()?;
    let width = ((WIDTH * c.editor.strip_dpi.max(96) + 48) / 96)
        .min(c.screen.w - 12)
        .min((c.screen.h - 12) * WIDTH / HEIGHT)
        .max(1);
    let scale = Scale(width);
    let h = scale.px(HEIGHT);
    let gap = scale.px(6);
    let x = bar.x.min(c.screen.w - width - gap).max(gap);
    let below = bar.y + bar.h + gap;
    let y = if below + h + gap <= c.screen.h {
        below
    } else {
        (bar.y - h - gap).max(gap)
    };
    Some(Area { x, y, w: width, h })
}

pub(in crate::surface) fn refresh_language(owner: HWND) {
    unsafe {
        let panel = GetDlgItem(owner, PANEL);
        if !panel.is_null() {
            PostMessageW(panel, platform_win::locale::CHANGED, 0, 0);
        }
    }
}

pub(in crate::surface) fn sync(owner: HWND) {
    let bounds = CANVASES.with_borrow(|all| all.get(&owner).and_then(bounds));
    unsafe {
        let child = GetDlgItem(owner, PANEL);
        let Some(a) = bounds else {
            if !child.is_null() {
                let focus = GetFocus();
                if focus == child || IsChild(child, focus) != 0 {
                    SetFocus(owner);
                }
                DestroyWindow(child);
            }
            return;
        };
        if !child.is_null() {
            let mut p = POINT::default();
            ClientToScreen(child, &mut p);
            ScreenToClient(owner, &mut p);
            if (p.x, p.y) != (a.x, a.y) {
                SetWindowPos(child, HWND_TOP, a.x, a.y, a.w, a.h, SWP_NOACTIVATE);
            }
            return;
        }
        let instance = GetModuleHandleW(null_mut());
        RegisterClassW(&WNDCLASSW {
            lpszClassName: CLASS,
            lpfnWndProc: Some(panel_proc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            ..Default::default()
        });
        let child = CreateWindowExW(
            0,
            CLASS,
            wide(tr("水印")).as_ptr(),
            WS_CHILD | WS_CLIPCHILDREN,
            a.x,
            a.y,
            a.w,
            a.h,
            owner,
            PANEL as HMENU,
            instance,
            null_mut(),
        );
        if child.is_null() || !fields(child) {
            if !child.is_null() {
                DestroyWindow(child);
            }
            update(owner, |c| {
                c.editor.pick(Tool::Select);
                c.editor.status = Some("无法打开水印设置");
            });
            return;
        }
        let radius = Scale(a.w).px(18);
        let region = CreateRoundRectRgn(0, 0, a.w + 1, a.h + 1, radius, radius);
        if !region.is_null() && SetWindowRgn(child, region, 0) == 0 {
            DeleteObject(region);
        }
        ShowWindow(child, SW_SHOWNOACTIVATE);
        if session::foreground(owner) {
            focus(child, TEXT);
            SendMessageW(GetDlgItem(child, TEXT.into()), EM_SETSEL, 0, -1);
        }
    }
}

pub(in crate::surface) fn type_content(owner: HWND, key: usize) -> bool {
    unsafe {
        let panel = GetDlgItem(owner, PANEL);
        if panel.is_null() || !session::foreground(owner) {
            return false;
        }
        focus(panel, TEXT);
        SendMessageW(GetDlgItem(panel, TEXT.into()), WM_CHAR, key, 0);
        true
    }
}

fn state(panel: HWND) -> Option<(Watermark, Controls)> {
    let owner = unsafe { GetParent(panel) };
    CANVASES.with_borrow(|all| {
        let c = all.get(&owner)?;
        (c.editor.tool == Tool::Watermark && !c.pinned)
            .then(|| (c.editor.watermark_settings(), c.editor.water_controls))
    })
}

fn fields(panel: HWND) -> bool {
    let Some((mark, _)) = state(panel) else {
        return false;
    };
    let scale = Scale::for_window(panel);
    unsafe {
        let font = CreateFontW(
            -scale.px(13),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET.into(),
            0,
            0,
            ANTIALIASED_QUALITY.into(),
            0,
            w!("Microsoft YaHei UI"),
        );
        if font.is_null() {
            return false;
        }
        SetWindowLongPtrW(panel, GWLP_USERDATA, font as isize);
        for (id, value, width, limit) in [
            (TEXT, mark.content, 166, 200usize),
            (SIZE, mark.grid.font_size.to_string(), 34, 3),
            (ANGLE, mark.grid.rotation.to_string(), 40, 4),
        ] {
            let y = ROWS[usize::from(id - 1)] + 4;
            let edit = CreateWindowExW(
                0,
                w!("EDIT"),
                wide(&value).as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
                scale.px(67),
                scale.px(y),
                scale.px(width),
                scale.px(19),
                panel,
                id as usize as HMENU,
                GetModuleHandleW(null_mut()),
                null_mut(),
            );
            if edit.is_null() || SetWindowSubclass(edit, Some(edit_proc), usize::from(id), 0) == 0 {
                return false;
            }
            SendMessageW(edit, WM_SETFONT, font as usize, 0);
            SendMessageW(edit, EM_SETLIMITTEXT, limit, 0);
            if id == TEXT {
                SendMessageW(edit, EM_SETCUEBANNER, 0, wide(tr("输入水印文字")).as_ptr() as isize);
            }
        }
    }
    true
}

fn change(panel: HWND, f: impl FnOnce(&mut Watermark)) {
    let Some((mut mark, _)) = state(panel) else {
        return;
    };
    let old = mark.clone();
    f(&mut mark);
    if mark == old {
        return;
    }
    let owner = unsafe { GetParent(panel) };
    session::changed(owner);
    let mut area = RECT::default();
    let mut changed_handles = false;
    update(owner, |c| {
        let adjustable = c.adjustable();
        c.editor.preview_watermark(c.selection, &mark);
        changed_handles = adjustable != c.adjustable();
        if changed_handles {
            c.invalidate_handles(owner);
        }
        let r = c.image_view();
        area = RECT {
            left: r.x,
            top: r.y,
            right: r.x + r.w,
            bottom: r.y + r.h,
        };
    });
    unsafe {
        InvalidateRect(panel, null_mut(), 0);
        InvalidateRect(owner, &area, 0);
        if changed_handles {
            InvalidateRect(
                owner,
                &RECT {
                    left: 0,
                    top: 0,
                    right: i16::MAX.into(),
                    bottom: 48,
                },
                0,
            );
        }
    }
}

fn input(panel: HWND, id: u8) {
    let mut text = [0u16; 257];
    let n = unsafe {
        GetWindowTextW(
            GetDlgItem(panel, id.into()),
            text.as_mut_ptr(),
            text.len() as i32,
        )
    };
    let value = String::from_utf16_lossy(&text[..n.max(0) as usize]);
    change(panel, |mark| match id {
        TEXT => mark.content = value.trim().chars().filter(|c| !c.is_control()).collect(),
        SIZE => {
            if let Ok(n) = value.parse::<i32>() {
                mark.grid.font_size = n.clamp(8, 200) as u8;
            }
        }
        ANGLE => {
            if let Ok(n) = value.parse::<i32>() {
                mark.grid.rotation = n.clamp(-180, 180) as i16;
            }
        }
        _ => {}
    });
}

fn number(panel: HWND, id: u8, delta: i32) {
    let Some((mark, _)) = state(panel) else {
        return;
    };
    let n = match id {
        SIZE => (i32::from(mark.grid.font_size) + delta).clamp(8, 200),
        ANGLE => (i32::from(mark.grid.rotation) + delta).clamp(-180, 180),
        _ => return,
    };
    unsafe {
        let edit = GetDlgItem(panel, id.into());
        SetWindowTextW(edit, wide(&n.to_string()).as_ptr());
        SendMessageW(edit, EM_SETSEL, 0, -1);
    }
}

fn focus(panel: HWND, id: u8) {
    let owner = unsafe { GetParent(panel) };
    update(owner, |c| c.editor.water_controls.focus = id);
    unsafe {
        let target = if matches!(id, TEXT | SIZE | ANGLE) {
            GetDlgItem(panel, id.into())
        } else {
            panel
        };
        if !target.is_null() {
            SetFocus(target);
        }
        InvalidateRect(panel, null_mut(), 0);
    }
}

fn activate(panel: HWND, id: u8) {
    let owner = unsafe { GetParent(panel) };
    if !session::foreground(owner) {
        return;
    }
    let Some((mark, _)) = state(panel) else {
        return;
    };
    match id {
        DATE => change(panel, |m| m.date = !m.date),
        COLOR => {
            let flip = |c: u32| (c & 0xff00) | (c >> 16) | ((c & 255) << 16);
            if let Some(rgb) = crate::settings::pick_accent(owner, flip(mark.color))
                && unsafe { GetDlgItem(owner, PANEL) } == panel
            {
                change(panel, |m| m.color = flip(rgb));
            }
        }
        APPLY if mark.content.is_empty() && !mark.date => focus(panel, TEXT),
        CANCEL | APPLY => {
            update(owner, |c| {
                if id == APPLY {
                    c.editor.apply_watermark()
                } else {
                    c.editor.pick(Tool::Select)
                }
            });
            unsafe {
                SetFocus(owner);
                InvalidateRect(owner, null_mut(), 0);
            }
        }
        _ => {}
    }
}

fn key(panel: HWND, id: u8, key: u16) -> bool {
    match key {
        VK_TAB => {
            let prev = unsafe { GetKeyState(VK_SHIFT.into()) } < 0;
            focus(
                panel,
                if prev {
                    if id == TEXT { APPLY } else { id - 1 }
                } else {
                    id % APPLY + 1
                },
            );
        }
        VK_ESCAPE => activate(panel, CANCEL),
        VK_RETURN => activate(
            panel,
            if matches!(id, CANCEL | DATE | COLOR) {
                id
            } else {
                APPLY
            },
        ),
        VK_SPACE if matches!(id, DATE | COLOR | CANCEL | APPLY) => activate(panel, id),
        VK_UP | VK_DOWN if matches!(id, SIZE | ANGLE) => {
            number(panel, id, if key == VK_UP { 1 } else { -1 })
        }
        VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN if matches!(id, OPACITY | SPACING) => {
            let delta = if matches!(key, VK_LEFT | VK_DOWN) {
                -5
            } else {
                5
            };
            change(panel, |m| {
                let value = if id == OPACITY {
                    &mut m.opacity
                } else {
                    &mut m.grid.spacing
                };
                *value = (i32::from(*value) + delta).clamp(5, 100) as u8;
            });
        }
        _ => return false,
    }
    true
}

unsafe extern "system" fn edit_proc(
    edit: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    id: usize,
    _: usize,
) -> isize {
    unsafe {
        let panel = GetParent(edit);
        match msg {
            WM_IME_STARTCOMPOSITION => {
                SetWindowLongPtrW(edit, GWLP_USERDATA, 1);
            }
            WM_IME_ENDCOMPOSITION => {
                SetWindowLongPtrW(edit, GWLP_USERDATA, 0);
            }
            WM_KEYDOWN if GetWindowLongPtrW(edit, GWLP_USERDATA) == 0 => {
                if wp == VK_A as usize && GetKeyState(VK_CONTROL.into()) < 0 {
                    SendMessageW(edit, EM_SETSEL, 0, -1);
                    return 0;
                }
                if key(panel, id as u8, wp as u16) {
                    return 0;
                }
            }
            WM_CHAR
                if matches!(wp, 1 | 9 | 13 | 27) && GetWindowLongPtrW(edit, GWLP_USERDATA) == 0 =>
            {
                return 0;
            }
            _ => {}
        }
        DefSubclassProc(edit, msg, wp, lp)
    }
}

fn hit(x: i32, y: i32) -> u8 {
    if (244..274).contains(&y) {
        return match x {
            91..=148 => CANCEL,
            156..=240 => APPLY,
            _ => 0,
        };
    }
    for (i, top) in ROWS.into_iter().enumerate() {
        if (top..top + 26).contains(&y) {
            let id = (i + 1) as u8;
            let right = match id {
                DATE => 163,
                COLOR => 106,
                SIZE | ANGLE => 128,
                _ => 240,
            };
            if (12..right).contains(&x) {
                return id;
            }
        }
    }
    0
}

fn slide(panel: HWND, id: u8, x: i32) {
    let value = (5 + ((x - 65).clamp(0, 130) * 19 + 65) / 130 * 5) as u8;
    change(panel, |m| {
        if id == OPACITY {
            m.opacity = value;
        } else {
            m.grid.spacing = value;
        }
    });
}

fn controls(panel: HWND, f: impl FnOnce(&mut Controls)) {
    let owner = unsafe { GetParent(panel) };
    update(owner, |c| f(&mut c.editor.water_controls));
    unsafe {
        InvalidateRect(panel, null_mut(), 0);
    }
}

unsafe extern "system" fn panel_proc(panel: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe {
        match msg {
            platform_win::locale::CHANGED => {
                SetWindowTextW(panel, wide(tr("水印")).as_ptr());
                let edit = GetDlgItem(panel, TEXT.into());
                if !edit.is_null() {
                    let cue = wide(tr("输入水印文字"));
                    SendMessageW(edit, EM_SETCUEBANNER, 0, cue.as_ptr() as isize);
                }
                InvalidateRect(panel, null_mut(), 0);
            }
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(panel, &mut ps);
                if let Some((mark, ui)) = state(panel) {
                    paint_panel::draw(panel, dc, &mark, ui);
                }
                EndPaint(panel, &ps);
            }
            WM_CTLCOLOREDIT => {
                let dc = wp as HDC;
                SetTextColor(dc, 0xf4f4f4);
                SetBkColor(dc, paint_panel::FIELD);
                SetDCBrushColor(dc, paint_panel::FIELD);
                return GetStockObject(DC_BRUSH) as isize;
            }
            WM_COMMAND if IsWindowVisible(panel) != 0 && lp != 0 => {
                let id = wp as u8;
                match (wp >> 16) as u32 {
                    EN_CHANGE => input(panel, id),
                    EN_SETFOCUS => controls(panel, |ui| ui.focus = id),
                    EN_KILLFOCUS => {
                        if matches!(id, SIZE | ANGLE) {
                            number(panel, id, 0);
                        }
                        InvalidateRect(panel, null_mut(), 0);
                    }
                    _ => {}
                }
            }
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
                let Some((_, ui)) = state(panel) else {
                    return 0;
                };
                let scale = Scale::for_window(panel);
                let x = scale.dip(lp as i16 as i32);
                let y = scale.dip((lp >> 16) as i16 as i32);
                let id = hit(x, y);
                if id != 0 {
                    SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                }
                if msg == WM_MOUSEMOVE {
                    if ui.hover != id {
                        controls(panel, |ui| ui.hover = id);
                        TrackMouseEvent(&mut TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: panel,
                            dwHoverTime: 0,
                        });
                    }
                    if GetCapture() == panel && matches!(ui.pressed, OPACITY | SPACING) {
                        slide(panel, ui.pressed, x);
                    }
                } else if msg == WM_LBUTTONDOWN && id != 0 {
                    focus(panel, id);
                    if matches!(id, SIZE | ANGLE | TEXT) {
                        if x >= 108 && id != TEXT {
                            number(
                                panel,
                                id,
                                if y - ROWS[usize::from(id - 1)] < 13 {
                                    1
                                } else {
                                    -1
                                },
                            );
                        }
                    } else {
                        SetCapture(panel);
                        controls(panel, |ui| ui.pressed = id);
                        if matches!(id, OPACITY | SPACING) {
                            slide(panel, id, x);
                        }
                    }
                } else if msg == WM_LBUTTONUP && GetCapture() == panel {
                    ReleaseCapture();
                    if matches!(ui.pressed, OPACITY | SPACING) {
                        slide(panel, ui.pressed, x);
                    } else if ui.pressed == id {
                        activate(panel, id);
                    }
                }
            }
            WM_CAPTURECHANGED => controls(panel, |ui| ui.pressed = 0),
            WM_MOUSELEAVE => controls(panel, |ui| ui.hover = 0),
            WM_KEYDOWN => {
                if let Some((_, ui)) = state(panel) {
                    key(panel, ui.focus.max(TEXT), wp as u16);
                }
            }
            WM_SETFOCUS | WM_KILLFOCUS => {
                InvalidateRect(panel, null_mut(), 0);
            }
            WM_NCDESTROY => {
                let font = SetWindowLongPtrW(panel, GWLP_USERDATA, 0) as HFONT;
                if !font.is_null() {
                    DeleteObject(font);
                }
                return DefWindowProcW(panel, msg, wp, lp);
            }
            _ => return DefWindowProcW(panel, msg, wp, lp),
        }
    }
    0
}
