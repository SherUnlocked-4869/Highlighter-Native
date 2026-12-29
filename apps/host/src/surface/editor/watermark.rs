//! The non-modal panel is a child of the capture window. Only its preview
//! is part of the scene. Native text controls provide IME, selection and paste.
use super::*;
use crate::{chrome::PanelBuffer, settings::watermark::Watermark};
use platform_win::appearance::{ToolbarTheme, colorref};
use windows_sys::Win32::UI::{
    Controls::{EM_SETCUEBANNER, EM_SETLIMITTEXT, EM_SETSEL, WM_MOUSELEAVE},
    Shell::{DefSubclassProc, SetWindowSubclass},
};
mod paint_panel;
#[cfg(test)]
mod tests;

thread_local! {
    static BUFFER: PanelBuffer = PanelBuffer::default();
}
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
const DATE_END: i32 = 230;
const ACTIONS: [(u8, i32, i32, &str); 2] = [(CANCEL, 91, 57, "取消"), (APPLY, 156, 84, "添加水印")];
const ROWS: [i32; 7] = [12, 46, 74, 104, 136, 166, 200];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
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
        // The unique inverse of the rounded left/top bounds, including
        // the first and last physical pixel at fractional scaling.
        (px * WIDTH + WIDTH / 2 - 1).div_euclid(self.0)
    }
    fn control_row(self, id: u8) -> Option<RECT> {
        match id {
            TEXT..=ANGLE => Some(self.rect(8, ROWS[usize::from(id - 1)], 232, 26)),
            CANCEL | APPLY => Some(self.rect(91, 244, 149, 30)),
            _ => None,
        }
    }
    fn diameter(self, theme: ToolbarTheme) -> i32 {
        if theme.tones.high_contrast() {
            0
        } else {
            self.px(2 * theme.radius.min(9))
        }
    }
    // A child HWND only supports a binary region. Leave four small squares
    // to the parent, which composites them on top of the actual selection.
    fn region(self, theme: ToolbarTheme) -> HRGN {
        let d = self.diameter(theme);
        if d <= 1 {
            return null_mut();
        }
        let c = (d + 1) / 2;
        let (w, h) = (self.0, self.px(HEIGHT));
        unsafe {
            let rows = CreateRectRgn(0, c, w, h - c);
            let cols = CreateRectRgn(c, 0, w - c, h);
            let ok =
                !rows.is_null() && !cols.is_null() && CombineRgn(rows, rows, cols, RGN_OR) != 0;
            if !cols.is_null() {
                DeleteObject(cols);
            }
            if ok {
                return rows;
            }
            if !rows.is_null() {
                DeleteObject(rows);
            }
            null_mut()
        }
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
    Some(layout(c.screen, c.strip_bounds()?, c.editor.strip_dpi))
}

fn layout(screen: Area, bar: Area, dpi: i32) -> Area {
    let width = (WIDTH * dpi.max(96) + 48) / 96;
    let gap = Scale(width)
        .px(6)
        .min((screen.w.min(screen.h) - 1).max(0) / 2);
    let fit = |w: i32, h: i32| width.min(w - gap * 2).min((h - gap * 2) * WIDTH / HEIGHT);
    // Prefer below, then above. Use the side with enough room before
    // reducing the size of both the panel and its native edit controls.
    let available = [
        fit(screen.w, screen.h - bar.y - bar.h),
        fit(screen.w, bar.y),
        fit(screen.w - bar.x - bar.w, screen.h),
        fit(bar.x, screen.h),
    ];
    let best = available.iter().copied().max().unwrap_or_default();
    let w = if best > 0 {
        best
    } else {
        fit(screen.w, screen.h).max(1)
    };
    let h = Scale(w).px(HEIGHT);
    let x = bar.x.min(screen.w - w - gap).max(gap);
    let y = bar.y.min(screen.h - h - gap).max(gap);
    let (x, y) = match available.iter().position(|&v| v == w) {
        Some(0) => (x, bar.y + bar.h + gap),
        Some(1) => (x, bar.y - h - gap),
        Some(2) => (bar.x + bar.w + gap, y),
        Some(3) => (bar.x - w - gap, y),
        _ => (x, y),
    };
    Area { x, y, w, h }
}

pub(in crate::surface) fn paint_shell(c: &Canvas, dc: HDC) {
    let Some(a) = bounds(c) else { return };
    let r = RECT {
        left: a.x,
        top: a.y,
        right: a.x + a.w,
        bottom: a.y + a.h,
    };
    unsafe {
        if RectVisible(dc, &r) == 0 {
            return;
        }
        let saved = SaveDC(dc);
        if saved != 0 {
            paint_panel::shell(dc, r, c.editor.toolbar_theme);
            RestoreDC(dc, saved);
        }
    }
}

fn snapshot(panel: HWND) -> Option<(Controls, ToolbarTheme)> {
    let owner = unsafe { GetParent(panel) };
    CANVASES.with(|all| {
        let all = all.try_borrow().ok()?;
        let editor = &all.get(&owner)?.editor;
        (editor.tool == Tool::Watermark).then_some((editor.water_controls, editor.toolbar_theme))
    })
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
    let bounds = CANVASES.with_borrow(|all| {
        let c = all.get(&owner)?;
        Some((bounds(c)?, c.editor.toolbar_theme))
    });
    unsafe {
        let child = GetDlgItem(owner, PANEL);
        let Some((a, theme)) = bounds else {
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
            let mut r = RECT::default();
            GetClientRect(child, &mut r);
            let resized = (r.right, r.bottom) != (a.w, a.h);
            if ((p.x, p.y) != (a.x, a.y) || resized)
                && SetWindowPos(
                    child,
                    HWND_TOP,
                    a.x,
                    a.y,
                    a.w,
                    a.h,
                    SWP_NOACTIVATE | SWP_NOREDRAW,
                ) != 0
            {
                let old = RECT {
                    left: p.x,
                    top: p.y,
                    right: p.x + r.right,
                    bottom: p.y + r.bottom,
                };
                InvalidateRect(owner, &old, 0);
                if resized {
                    // Preserve the EDIT children, selection and IME state.
                    layout_fields(child);
                    position(owner, child, a, theme);
                } else {
                    invalidate_shell(owner, a);
                }
                RedrawWindow(
                    child,
                    null_mut(),
                    null_mut(),
                    RDW_INVALIDATE | RDW_NOERASE | RDW_ALLCHILDREN,
                );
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
        position(owner, child, a, theme);
        ShowWindow(child, SW_SHOWNOACTIVATE);
        if session::foreground(owner) {
            focus(child, TEXT);
            SendMessageW(GetDlgItem(child, TEXT.into()), EM_SETSEL, 0, -1);
        }
        RedrawWindow(
            child,
            null_mut(),
            null_mut(),
            RDW_INVALIDATE | RDW_NOERASE | RDW_UPDATENOW | RDW_ALLCHILDREN,
        );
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

fn invalidate_shell(owner: HWND, a: Area) {
    let r = RECT {
        left: a.x,
        top: a.y,
        right: a.x + a.w,
        bottom: a.y + a.h,
    };
    unsafe {
        InvalidateRect(owner, &r, 0);
    }
}

fn position(owner: HWND, panel: HWND, a: Area, theme: ToolbarTheme) {
    let region = Scale(a.w).region(theme);
    unsafe {
        if SetWindowRgn(panel, region, 0) == 0 && !region.is_null() {
            DeleteObject(region);
            SetWindowRgn(panel, null_mut(), 0);
        }
    }
    invalidate_shell(owner, a);
}

fn layout_fields(panel: HWND) -> bool {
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
        let previous = SetWindowLongPtrW(panel, GWLP_USERDATA, font as isize) as HFONT;
        for (id, width) in [(TEXT, 166), (SIZE, 34), (ANGLE, 40)] {
            let y = ROWS[usize::from(id - 1)] + 4;
            let r = scale.rect(67, y, width, 19);
            let edit = GetDlgItem(panel, id.into());
            SetWindowPos(
                edit,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW,
            );
            SendMessageW(edit, WM_SETFONT, font as usize, 0);
        }
        if !previous.is_null() {
            DeleteObject(previous);
        }
    }
    true
}

fn fields(panel: HWND) -> bool {
    let Some((mark, _)) = state(panel) else {
        return false;
    };
    unsafe {
        for (id, value, limit) in [
            (TEXT, mark.content, 200usize),
            (SIZE, mark.grid.font_size.to_string(), 3),
            (ANGLE, mark.grid.rotation.to_string(), 4),
        ] {
            let edit = CreateWindowExW(
                0,
                w!("EDIT"),
                wide(&value).as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
                0,
                0,
                1,
                1,
                panel,
                id as usize as HMENU,
                GetModuleHandleW(null_mut()),
                null_mut(),
            );
            if edit.is_null() || SetWindowSubclass(edit, Some(edit_proc), usize::from(id), 0) == 0 {
                return false;
            }
            SendMessageW(edit, EM_SETLIMITTEXT, limit, 0);
            if id == TEXT {
                SendMessageW(
                    edit,
                    EM_SETCUEBANNER,
                    0,
                    wide(tr("输入水印文字")).as_ptr() as isize,
                );
            }
        }
    }
    layout_fields(panel)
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
        return ACTIONS
            .iter()
            .find_map(|&(id, left, w, _)| (left..left + w).contains(&x).then_some(id))
            .unwrap_or(0);
    }
    for (i, top) in ROWS.into_iter().enumerate() {
        if (top..top + 26).contains(&y) {
            let id = (i + 1) as u8;
            let right = match id {
                DATE => DATE_END,
                COLOR => 106,
                SIZE | ANGLE => 128,
                _ => 240,
            };
            if (8..right).contains(&x) {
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
    let mut change = None;
    update(owner, |c| {
        let ui = &mut c.editor.water_controls;
        let prev = *ui;
        f(ui);
        if prev != *ui {
            change = Some((prev, *ui));
        }
    });
    let Some((before, after)) = change else {
        return;
    };
    let scale = Scale::for_window(panel);
    for (old, new) in [
        (before.hover, after.hover),
        (before.pressed, after.pressed),
        (before.focus, after.focus),
    ] {
        if old == new {
            continue;
        }
        for id in [old, new] {
            if let Some(r) = scale.control_row(id) {
                unsafe {
                    InvalidateRect(panel, &r, 0);
                }
            }
        }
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
                if let Some((mark, ui)) = state(panel)
                    && let Some((_, theme)) = snapshot(panel)
                {
                    let scale = Scale::for_window(panel);
                    let area = scale.rect(0, 0, WIDTH, HEIGHT);
                    let focus = GetFocus();
                    let focused = focus == panel || IsChild(panel, focus) != 0;
                    BUFFER.with(|slot| {
                        slot.paint(dc, area, ps.rcPaint, |target| {
                            paint_panel::draw(target, scale, &mark, ui, theme, focused)
                        })
                    });
                }
                EndPaint(panel, &ps);
            }
            WM_CTLCOLOREDIT => {
                let dc = wp as HDC;
                let t = snapshot(panel)
                    .map(|(_, theme)| theme)
                    .unwrap_or_default()
                    .tones;
                SetTextColor(dc, colorref(t.ink));
                SetBkColor(dc, colorref(t.raised));
                SetDCBrushColor(dc, colorref(t.raised));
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
                let Some((ui, _)) = snapshot(panel) else {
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
                    }
                    if ui.hover == 0 && id != 0 {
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
                if let Some((ui, _)) = snapshot(panel) {
                    key(panel, ui.focus.max(TEXT), wp as u16);
                }
            }
            WM_SETFOCUS | WM_KILLFOCUS => {
                InvalidateRect(panel, null_mut(), 0);
            }
            WM_NCDESTROY => {
                BUFFER.with(PanelBuffer::clear);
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
