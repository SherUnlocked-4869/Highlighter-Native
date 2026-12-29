//! Scrolling capture controller. Drawing, hit targets and child windows all
//! use the same logical coordinates rebased to the visible frame.
use super::*;
use crate::chrome::PanelBuffer;
use platform_win::appearance::{ToolbarTheme, colorref as color};
mod paint;
#[cfg(test)]
mod tests;
use windows_sys::Win32::UI::Controls::{
    EM_SETLIMITTEXT, TOOLTIPS_CLASSW, TTF_SUBCLASS, TTM_ADDTOOLW, TTM_NEWTOOLRECTW,
    TTM_SETMAXTIPWIDTH, TTM_UPDATETIPTEXTW, TTS_ALWAYSTIP, TTS_NOANIMATE, TTS_NOFADE, TTS_NOPREFIX,
    TTTOOLINFOW,
};

const INPUTS: [(i32, i32); 2] = [(71, 129), (72, 231)];

const fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
const FRAME: RECT = rect(8, 8, 404, 554);
const BUTTONS: [(Button, RECT); 12] = [
    (Button::Close, rect(371, 16, 30, 30)),
    (Button::SkipHistory, rect(210, 16, 152, 30)),
    (Button::Drag, rect(9, 9, 196, 44)),
    (Button::Vertical, rect(24, 388, 122, 32)),
    (Button::Horizontal, rect(149, 388, 122, 32)),
    (Button::Adjust, rect(274, 388, 122, 32)),
    (Button::Toggle, rect(21, 472, 208, 32)),
    (Button::Undo, rect(235, 472, 164, 32)),
    // Leave enough room for the complete Quick save label and icon.
    (Button::Pin, rect(18, 515, 84, 37)),
    (Button::Save, rect(105, 515, 91, 37)),
    (Button::Fast, rect(199, 515, 110, 37)),
    (Button::Copy, rect(312, 515, 90, 37)),
];

#[derive(Clone, Copy)]
struct Dpi(i32);

impl Dpi {
    fn fit(work: RECT, requested: i32) -> Self {
        let max_x = (work.right - work.left - 12).max(1) * 96 / (FRAME.right - FRAME.left);
        let max_y = (work.bottom - work.top - 12).max(1) * 96 / (FRAME.bottom - FRAME.top);
        Self(requested.clamp(96, 480).min(max_x).min(max_y).max(1))
    }
    fn for_width(width: i32) -> Self {
        let design = FRAME.right - FRAME.left;
        Self(((width * 96 + design / 2) / design).clamp(1, 480))
    }
    fn of(hwnd: HWND) -> Self {
        let mut r = RECT::default();
        unsafe {
            if GetClientRect(hwnd, &mut r) != 0 && r.right > 0 {
                Self::for_width(r.right)
            } else {
                Self(GetDpiForWindow(hwnd).clamp(96, 480) as i32)
            }
        }
    }
    fn px(self, n: i32) -> i32 {
        (n * self.0 + 48) / 96
    }
    // The layout still uses its original design coordinates. The old
    // invisible margin is no longer part of the popup window or hit area.
    fn bounds(self, r: RECT) -> RECT {
        RECT {
            left: self.px(r.left - FRAME.left),
            top: self.px(r.top - FRAME.top),
            right: self.px(r.right - FRAME.left),
            bottom: self.px(r.bottom - FRAME.top),
        }
    }
    fn hit(self, (x, y): Pt) -> Option<Button> {
        BUTTONS.into_iter().find_map(|(button, bounds)| {
            let r = self.bounds(bounds);
            (x >= r.left && x < r.right && y >= r.top && y < r.bottom).then_some(button)
        })
    }
    fn font(self) -> HFONT {
        unsafe {
            CreateFontW(
                -self.px(11).max(1),
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET as _,
                OUT_DEFAULT_PRECIS as _,
                CLIP_DEFAULT_PRECIS as _,
                CLEARTYPE_QUALITY as _,
                DEFAULT_PITCH as _,
                w!("Consolas"),
            )
        }
    }
}

pub(super) fn size(work: RECT, dpi: i32) -> (i32, i32, i32) {
    let d = Dpi::fit(work, dpi);
    let r = d.bounds(FRAME);
    (r.right, r.bottom, d.px(12))
}

fn place(work: RECT, suggested: RECT, dpi: i32) -> RECT {
    let (w, h, _) = size(work, dpi);
    let x = suggested
        .left
        .clamp(work.left, (work.right - w).max(work.left));
    let y = suggested
        .top
        .clamp(work.top, (work.bottom - h).max(work.top));
    rect(x, y, w, h)
}

pub(super) fn resize(suggested: RECT, dpi: i32) -> RECT {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as _,
        ..Default::default()
    };
    unsafe {
        if GetMonitorInfoW(
            MonitorFromRect(&suggested, MONITOR_DEFAULTTONEAREST),
            &mut info,
        ) == 0
        {
            return suggested;
        }
    }
    place(info.rcWork, suggested, dpi)
}

pub(super) fn present(hwnd: HWND) {
    unsafe {
        RedrawWindow(
            hwnd,
            null_mut(),
            null_mut(),
            RDW_INVALIDATE | RDW_NOERASE | RDW_UPDATENOW | RDW_ALLCHILDREN,
        );
    }
}

pub(super) fn hit(hwnd: HWND, pt: Pt) -> Option<Button> {
    Dpi::of(hwnd).hit(pt)
}

pub(super) fn invalidate_buttons<const N: usize>(hwnd: HWND, changed: [Option<Button>; N]) {
    let dpi = Dpi::of(hwnd);
    for (button, r) in BUTTONS {
        if button != Button::Drag && changed.contains(&Some(button)) {
            unsafe {
                InvalidateRect(hwnd, &dpi.bounds(r), 0);
            }
        }
    }
}

pub(super) fn invalidate_field(hwnd: HWND, id: i32) {
    if let Some(&(_, x)) = INPUTS.iter().find(|(v, _)| *v == id) {
        unsafe {
            InvalidateRect(hwnd, &Dpi::of(hwnd).bounds(rect(x, 432, 66, 28)), 0);
        }
    }
}

pub(super) fn edit_color(dc: HDC, edit: HWND) -> LRESULT {
    let theme = ACTIVE
        .with(|slot| slot.try_borrow().ok()?.as_ref().map(|s| s.theme))
        .unwrap_or_default();
    let t = theme.tones;
    unsafe {
        let enabled = IsWindowEnabled(edit) != 0;
        let bg = color(if enabled { t.raised } else { t.canvas });
        SetBkColor(dc, bg);
        SetDCBrushColor(dc, bg);
        SetTextColor(dc, color(if enabled { t.ink } else { t.secondary }));
        GetStockObject(DC_BRUSH) as LRESULT
    }
}

// The two native EDITs share one font. Keep it alive for the entire DPI
// epoch and never replace the edit controls or their text on state updates.
const FONT_PROP: *const u16 = w!("Highlighter.Scroll.EditFont");
const DPI_PROP: *const u16 = w!("Highlighter.Scroll.Dpi");
const TIPS_PROP: *const u16 = w!("Highlighter.Scroll.Tips");
const TIPS_STATE: *const u16 = w!("Highlighter.Scroll.TipState");

// One owned tooltip for the controller. Keep its static UTF-16 pointers
// valid between messages. Reconfigure only on DPI, language or output limits.
fn tooltips(hwnd: HWND, s: &State) {
    let dpi = Dpi::of(hwnd);
    let save_only = s.count > 0 && !copyable(s.width, s.height);
    let pin_limit = !save_only && s.width * s.height > 33_554_432;
    let tag = ((dpi.0 as usize) << 4)
        | ((platform_win::locale::current() as usize) << 2)
        | ((save_only as usize) << 1)
        | pin_limit as usize;
    unsafe {
        let previous = GetPropW(hwnd, TIPS_STATE) as usize;
        if previous == tag {
            return;
        }
        SetPropW(hwnd, TIPS_STATE, tag as HANDLE);
        let mut tips = GetPropW(hwnd, TIPS_PROP);
        let create = tips.is_null();
        if create {
            tips = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                TOOLTIPS_CLASSW,
                null_mut(),
                WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX | TTS_NOANIMATE | TTS_NOFADE,
                0,
                0,
                0,
                0,
                hwnd,
                null_mut(),
                GetModuleHandleW(null_mut()),
                null_mut(),
            );
            if tips.is_null() {
                return;
            }
            if SetWindowDisplayAffinity(tips, WDA_EXCLUDEFROMCAPTURE) == 0
                || SetPropW(hwnd, TIPS_PROP, tips) == 0
            {
                DestroyWindow(tips);
                return;
            }
        }
        let resize = tag >> 4 != previous >> 4;
        let language_changed = (tag ^ previous) & 12 != 0;
        if create || resize {
            SendMessageW(tips, TTM_SETMAXTIPWIDTH, 0, dpi.px(270) as LPARAM);
        }
        for (index, (button, bounds)) in BUTTONS.into_iter().enumerate() {
            let text = match button {
                Button::Close => pick(
                    w!("取消长截图"),
                    w!("Cancel scrolling capture"),
                    w!("取消長截圖"),
                ),
                Button::SkipHistory => pick(
                    w!("跳过本次长图的截图历史与缩略图。手动保存仍会写入文件"),
                    w!(
                        "Skip history and thumbnail for this capture. Manual saves still write the file."
                    ),
                    w!("略過本次長圖的截圖歷史與縮圖。手動儲存仍會寫入檔案"),
                ),
                Button::Undo => pick(
                    w!("暂停后撤回最近新增的一段，恢复之前的裁剪。彩线标出接缝"),
                    w!(
                        "Pause to undo the latest strip and restore the previous crop. The line marks the seam."
                    ),
                    w!("暫停後撤回最近新增的一段，還原之前的裁剪。彩線標出接縫"),
                ),
                Button::Vertical => pick(w!("纵向拼接"), w!("Stitch vertically"), w!("縱向拼接")),
                Button::Horizontal => {
                    pick(w!("横向拼接"), w!("Stitch horizontally"), w!("橫向拼接"))
                }
                Button::Adjust => pick(
                    w!("调整截图区域"),
                    w!("Adjust capture region"),
                    w!("調整截圖區域"),
                ),
                Button::Pin | Button::Copy if save_only => pick(
                    w!(
                        "拼接结果超过复制或贴图上限（长边 65535px 或 80000000 像素），仅可保存为文件"
                    ),
                    w!(
                        "Over the copy or pin limit (65535 px per side or 80 million pixels). Save to a file."
                    ),
                    w!(
                        "拼接結果超過複製或貼圖上限（長邊 65535px 或 80000000 像素），僅可儲存為檔案"
                    ),
                ),
                Button::Pin if pin_limit => pick(
                    w!("拼接结果超过贴图上限（33554432 像素），请复制或保存为文件"),
                    w!("Over the pin limit (33554432 pixels). Copy or save to a file."),
                    w!("拼接結果超過貼圖上限（33554432 像素），請複製或儲存為檔案"),
                ),
                Button::Pin => pick(w!("贴图"), w!("Pin"), w!("貼圖")),
                Button::Copy => pick(w!("复制并关闭"), w!("Copy and close"), w!("複製並關閉")),
                Button::Fast => pick(w!("快存"), w!("Quick save"), w!("快存")),
                Button::Save => pick(w!("保存"), w!("Save"), w!("儲存")),
                _ => continue,
            };
            let tool = TTTOOLINFOW {
                cbSize: size_of::<TTTOOLINFOW>() as u32,
                hwnd,
                uId: index + 1,
                uFlags: TTF_SUBCLASS,
                rect: dpi.bounds(bounds),
                lpszText: text.cast_mut(),
                ..Default::default()
            };
            let data = &tool as *const _ as LPARAM;
            if create {
                SendMessageW(tips, TTM_ADDTOOLW, 0, data);
            } else {
                if resize {
                    SendMessageW(tips, TTM_NEWTOOLRECTW, 0, data);
                }
                if language_changed
                    || (matches!(button, Button::Pin | Button::Copy) && tag & 3 != previous & 3)
                {
                    SendMessageW(tips, TTM_UPDATETIPTEXTW, 0, data);
                }
            }
        }
    }
}

fn layout_inputs(hwnd: HWND, region: bool, theme: ToolbarTheme) -> bool {
    let dpi = Dpi::of(hwnd);
    unsafe {
        if GetPropW(hwnd, DPI_PROP) as i32 == dpi.0 {
            return true;
        }
        let font = dpi.font();
        let old = GetPropW(hwnd, FONT_PROP);
        if font.is_null() || SetPropW(hwnd, FONT_PROP, font) == 0 {
            if !font.is_null() {
                DeleteObject(font);
            }
            return false;
        }
        for (id, x) in INPUTS {
            let input = GetDlgItem(hwnd, id);
            let b = dpi.bounds(rect(x + 7, 439, 52, 14));
            SendMessageW(input, WM_SETFONT, font as WPARAM, 0);
            SetWindowPos(
                input,
                null_mut(),
                b.left,
                b.top,
                b.right - b.left,
                b.bottom - b.top,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOREDRAW,
            );
            InvalidateRect(input, null_mut(), 0);
        }
        if !old.is_null() {
            DeleteObject(old);
        }
        SetPropW(hwnd, DPI_PROP, dpi.0 as usize as HANDLE);
        if region {
            let b = dpi.bounds(FRAME);
            let d = dpi.px(theme.radius * 2);
            let clip = CreateRoundRectRgn(0, 0, b.right + 1, b.bottom + 1, d, d);
            if clip.is_null() || SetWindowRgn(hwnd, clip, 0) == 0 {
                if !clip.is_null() {
                    DeleteObject(clip);
                }
                SetWindowRgn(hwnd, null_mut(), 0);
            }
        }
    }
    true
}

pub(super) fn create_inputs(hwnd: HWND, region: bool, theme: ToolbarTheme) -> bool {
    unsafe {
        for (id, _) in INPUTS {
            let edit = CreateWindowExW(
                0,
                w!("EDIT"),
                w!("0"),
                WS_CHILD
                    | WS_VISIBLE
                    | WS_TABSTOP
                    | WS_DISABLED
                    | (ES_NUMBER | ES_AUTOHSCROLL) as u32,
                0,
                0,
                0,
                0,
                hwnd,
                id as usize as HMENU,
                GetModuleHandleW(null_mut()),
                null_mut(),
            );
            if edit.is_null() {
                return false;
            }
            SendMessageW(edit, EM_SETLIMITTEXT, 9, 0);
        }
    }
    layout_inputs(hwnd, region, theme)
}

pub(super) fn release_inputs(hwnd: HWND) {
    BUFFER.with(PanelBuffer::clear);
    unsafe {
        // The owned tooltip is destroyed by Windows with the controller.
        RemovePropW(hwnd, TIPS_PROP);
        RemovePropW(hwnd, TIPS_STATE);
        RemovePropW(hwnd, DPI_PROP);
        let font = RemovePropW(hwnd, FONT_PROP);
        if !font.is_null() {
            for (id, _) in INPUTS {
                let edit = GetDlgItem(hwnd, id);
                if !edit.is_null() {
                    SendMessageW(edit, WM_SETFONT, 0, 0);
                }
            }
            DeleteObject(font);
        }
    }
}

pub(super) fn controls(hwnd: HWND, s: &State) {
    layout_inputs(hwnd, s.region, s.theme);
    tooltips(hwnd, s);
    let enabled = s.count != 0 && !s.running && !s.busy;
    unsafe {
        for (id, _) in INPUTS {
            let edit = GetDlgItem(hwnd, id);
            if !edit.is_null() && (IsWindowEnabled(edit) != 0) != enabled {
                EnableWindow(edit, i32::from(enabled));
            }
        }
    }
}

// One small UI backing store for the life of the controller, including
// its scaled preview only. No additional copy of the full stitched image.
thread_local! { static BUFFER: PanelBuffer = PanelBuffer::default(); }

pub(super) fn paint(hwnd: HWND, s: &State) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let target = BeginPaint(hwnd, &mut ps);
        if !target.is_null() {
            let dpi = Dpi::of(hwnd);
            let focus = GetFocus();
            let field = INPUTS
                .into_iter()
                .find_map(|(id, _)| (GetDlgItem(hwnd, id) == focus).then_some(id));
            BUFFER.with(|buffer| {
                buffer.paint(target, dpi.bounds(FRAME), ps.rcPaint, |dc| {
                    paint::Paint {
                        dc,
                        target,
                        dpi,
                        theme: s.theme,
                    }
                    .draw(s, field);
                })
            });
        }
        EndPaint(hwnd, &ps);
    }
}
