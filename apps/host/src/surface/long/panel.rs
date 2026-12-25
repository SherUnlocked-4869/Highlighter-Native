//! Scrolling capture controller. Drawing, hit targets and child windows all
//! use the same 420 × 570 logical layout, rounded at the edges for each DPI.
use super::*;
use windows_sys::Win32::UI::Controls::{
    EM_SETLIMITTEXT, TOOLTIPS_CLASSW, TTF_SUBCLASS, TTM_ADDTOOLW, TTM_NEWTOOLRECTW,
    TTM_SETMAXTIPWIDTH, TTM_UPDATETIPTEXTW, TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW,
};

const BG: u32 = 0x19191c;
const LINE: u32 = 0x2e2e30;
const MUTED: u32 = 0x9b9ba1;
const ACCENT: u32 = 0xe5a44c;
const EDIT: u32 = 0x29292c;
const DISABLED: u32 = 0x202023;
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
    (Button::Pin, rect(18, 515, 94, 37)),
    (Button::Save, rect(115, 515, 94, 37)),
    (Button::Fast, rect(212, 515, 93, 37)),
    (Button::Copy, rect(308, 515, 94, 37)),
];

#[derive(Clone, Copy)]
struct Dpi(i32);
impl Dpi {
    fn of(hwnd: HWND) -> Self {
        Self(unsafe { GetDpiForWindow(hwnd) }.max(96) as i32)
    }
    fn px(self, n: i32) -> i32 {
        (n * self.0 + 48) / 96
    }
    fn bounds(self, r: RECT) -> RECT {
        RECT {
            left: self.px(r.left),
            top: self.px(r.top),
            right: self.px(r.right),
            bottom: self.px(r.bottom),
        }
    }
    fn font(self, size: i32, bold: bool, mono: bool) -> HFONT {
        unsafe {
            CreateFontW(
                -self.px(size),
                0,
                0,
                0,
                if bold { 600 } else { 400 },
                0,
                0,
                0,
                DEFAULT_CHARSET as _,
                OUT_DEFAULT_PRECIS as _,
                CLIP_DEFAULT_PRECIS as _,
                CLEARTYPE_QUALITY as _,
                DEFAULT_PITCH as _,
                if mono {
                    w!("Consolas")
                } else {
                    w!("Microsoft YaHei UI")
                },
            )
        }
    }
}

pub(super) fn hit(hwnd: HWND, (x, y): Pt) -> Option<Button> {
    let dpi = Dpi::of(hwnd);
    // Close precedes the drag strip that contains it.
    BUTTONS.into_iter().find_map(|(button, bounds)| {
        let r = dpi.bounds(bounds);
        (x >= r.left && x < r.right && y >= r.top && y < r.bottom).then_some(button)
    })
}

fn color(rgb: u32) -> u32 {
    rgb.swap_bytes() >> 8
}

pub(super) fn edit_color(dc: HDC, edit: HWND) -> LRESULT {
    unsafe {
        let enabled = IsWindowEnabled(edit) != 0;
        let bg = color(if enabled { EDIT } else { DISABLED });
        SetBkColor(dc, bg);
        SetDCBrushColor(dc, bg);
        SetTextColor(dc, color(if enabled { 0xeeeeee } else { 0x707078 }));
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
                WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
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
                Button::Close => pick(w!("取消长截图"), w!("Cancel scrolling capture"), w!("取消長截圖")),
                Button::SkipHistory => pick(
                    w!("跳过本次长图的截图历史与缩略图。手动保存仍会写入文件"),
                    w!("Skip history and thumbnail for this capture. Manual saves still write the file."),
                    w!("略過本次長圖的截圖歷史與縮圖。手動儲存仍會寫入檔案"),
                ),
                Button::Undo => pick(
                    w!("暂停后撤回最近新增的一段，恢复之前的裁剪。彩线标出接缝"),
                    w!("Pause to undo the latest strip and restore the previous crop. The line marks the seam."),
                    w!("暫停後撤回最近新增的一段，還原之前的裁剪。彩線標出接縫"),
                ),
                Button::Vertical => pick(w!("纵向拼接"), w!("Stitch vertically"), w!("縱向拼接")),
                Button::Horizontal => pick(w!("横向拼接"), w!("Stitch horizontally"), w!("橫向拼接")),
                Button::Adjust => pick(w!("调整截图区域"), w!("Adjust capture region"), w!("調整截圖區域")),
                Button::Pin | Button::Copy if save_only => pick(
                    w!("拼接结果超过复制或贴图上限（长边 65535px 或 80000000 像素），仅可保存为文件"),
                    w!("Over the copy or pin limit (65535 px per side or 80 million pixels). Save to a file."),
                    w!("拼接結果超過複製或貼圖上限（長邊 65535px 或 80000000 像素），僅可儲存為檔案"),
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
                if language_changed || (matches!(button, Button::Pin | Button::Copy) && tag & 3 != previous & 3) {
                    SendMessageW(tips, TTM_UPDATETIPTEXTW, 0, data);
                }
            }
        }
    }
}

fn layout_inputs(hwnd: HWND) -> bool {
    let dpi = Dpi::of(hwnd);
    unsafe {
        if GetPropW(hwnd, DPI_PROP) as i32 == dpi.0 {
            return true;
        }
        let font = dpi.font(11, false, true);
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
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            InvalidateRect(input, null_mut(), 1);
        }
        if !old.is_null() {
            DeleteObject(old);
        }
        SetPropW(hwnd, DPI_PROP, dpi.0 as usize as HANDLE);
        let b = dpi.bounds(FRAME);
        let d = dpi.px(36);
        let clip = CreateRoundRectRgn(b.left, b.top, b.right + 1, b.bottom + 1, d, d);
        if !clip.is_null() && SetWindowRgn(hwnd, clip, 1) == 0 {
            DeleteObject(clip);
        }
    }
    true
}

pub(super) fn create_inputs(hwnd: HWND) -> bool {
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
    layout_inputs(hwnd)
}

pub(super) fn release_inputs(hwnd: HWND) {
    BUFFER.with(|slot| {
        if let Ok(mut buffer) = slot.try_borrow_mut() {
            buffer.take();
        }
    });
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
    layout_inputs(hwnd);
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

struct Paint {
    dc: HDC,
    dpi: Dpi,
    fonts: [HFONT; 5],
}

// Only one controller exists on the window thread. Keep the small backing
// bitmap and fonts for its lifetime, never the desktop or full stitched image.
thread_local! { static BUFFER: RefCell<Option<Buffer>> = const { RefCell::new(None) }; }
struct Buffer {
    paint: Paint,
    bitmap: HBITMAP,
}
impl Buffer {
    fn new(target: HDC, dpi: Dpi) -> Option<Self> {
        unsafe {
            let dc = CreateCompatibleDC(target);
            if dc.is_null() {
                return None;
            }
            let bitmap = CreateCompatibleBitmap(target, dpi.px(420), dpi.px(570));
            if bitmap.is_null() || SelectObject(dc, bitmap).is_null() {
                if !bitmap.is_null() {
                    DeleteObject(bitmap);
                }
                DeleteDC(dc);
                return None;
            }
            let fonts = [
                dpi.font(14, true, false),
                dpi.font(13, true, false),
                dpi.font(12, false, false),
                dpi.font(11, false, true),
                dpi.font(11, false, false),
            ];
            Some(Self {
                paint: Paint { dc, dpi, fonts },
                bitmap,
            })
        }
    }
}
impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe {
            DeleteDC(self.paint.dc);
            DeleteObject(self.bitmap);
            for font in self.paint.fonts {
                if !font.is_null() {
                    DeleteObject(font);
                }
            }
        }
    }
}
impl Paint {
    fn surface(&self, bounds: RECT, radius: i32, rgb: u32) {
        let r = self.dpi.bounds(bounds);
        unsafe {
            SetDCBrushColor(self.dc, color(rgb));
            if radius == 0 {
                FillRect(self.dc, &r, GetStockObject(DC_BRUSH));
            } else {
                let d = self.dpi.px(radius * 2);
                RoundRect(self.dc, r.left, r.top, r.right, r.bottom, d, d);
            }
        }
    }
    fn label(&self, bounds: RECT, text: &str, rgb: u32, align: u32) {
        let mut r = self.dpi.bounds(bounds);
        let mut buffer = wide(tr(text));
        unsafe {
            SetTextColor(self.dc, color(rgb));
            DrawTextW(
                self.dc,
                buffer.as_mut_ptr(),
                -1,
                &mut r,
                align | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
        }
    }
    fn font(&self, index: usize, draw: impl FnOnce()) {
        let font = self.fonts[index];
        if font.is_null() {
            return draw();
        }
        unsafe {
            let old = SelectObject(self.dc, font);
            draw();
            if !old.is_null() {
                SelectObject(self.dc, old);
            }
        }
    }

    fn icon(&self, button: Button, x: i32, y: i32, rgb: u32) {
        // Paths use the 24 × 24 coordinate space of the original action SVGs.
        let paths: &[&[Pt]] = match button {
            Button::Pin => &[
                &[
                    (9, 4),
                    (15, 4),
                    (14, 10),
                    (17, 13),
                    (17, 15),
                    (7, 15),
                    (7, 13),
                    (10, 10),
                    (9, 4),
                ],
                &[(12, 15), (12, 20)],
            ],
            Button::Save => &[
                &[(5, 4), (16, 4), (19, 7), (19, 20), (5, 20), (5, 4)],
                &[(8, 4), (8, 10), (15, 10), (15, 4)],
                &[(8, 20), (8, 14), (16, 14), (16, 20)],
            ],
            Button::Fast => &[
                &[(12, 4), (12, 15)],
                &[(7, 11), (12, 16), (17, 11)],
                &[(5, 20), (19, 20)],
            ],
            Button::Copy => &[&[(5, 12), (10, 18), (19, 7)]],
            Button::Vertical => &[
                &[(5, 10), (12, 3), (19, 10)],
                &[(5, 14), (12, 21), (19, 14)],
                &[(10, 6), (10, 18)],
                &[(14, 6), (14, 18)],
            ],
            Button::Horizontal => &[
                &[(10, 5), (3, 12), (10, 19)],
                &[(14, 5), (21, 12), (14, 19)],
                &[(6, 10), (18, 10)],
                &[(6, 14), (18, 14)],
            ],
            Button::Adjust => &[
                &[(6, 6), (18, 6), (18, 18), (6, 18), (6, 6)],
                &[(12, 2), (12, 22)],
                &[(2, 12), (22, 12)],
            ],
            Button::Close => &[&[(5, 5), (19, 19)], &[(5, 19), (19, 5)]],
            _ => return,
        };
        let edge = self.dpi.px(if button == Button::Close { 18 } else { 15 });
        let left = self.dpi.px(x) - edge / 2;
        let top = self.dpi.px(y) - edge / 2;
        unsafe {
            let pen = CreatePen(PS_SOLID, (edge + 6) / 13, color(rgb));
            if pen.is_null() {
                return;
            }
            let old = SelectObject(self.dc, pen);
            let mut points = [POINT::default(); 9];
            for path in paths {
                for (pt, &(u, v)) in points.iter_mut().zip(*path) {
                    pt.x = left + (u * edge + 12) / 24;
                    pt.y = top + (v * edge + 12) / 24;
                }
                Polyline(self.dc, points.as_ptr(), path.len() as i32);
            }
            SelectObject(self.dc, old);
            DeleteObject(pen);
        }
    }

    fn button(&self, s: &State, b: Button, r: RECT) {
        use Button::*;
        let label = match b {
            Drag => return,
            Close => "",
            SkipHistory if s.skip_history => pick("✓ 本次不存历史", "✓ Skip history", "✓ 本次不存歷史"),
            SkipHistory => pick("□ 本次不存历史", "□ Skip history", "□ 本次不存歷史"),
            Vertical => "纵向",
            Horizontal => "横向",
            Adjust if s.adjusting => "完成",
            Adjust => "选区",
            Toggle if s.running => "暂停",
            Toggle if s.count > 0 => "继续",
            Toggle => "开始",
            Undo => "撤回上一段",
            Pin => pick("贴图", "Pin", "貼圖"),
            Save => "保存",
            Fast => pick("快存", "Quick save", "快存"),
            Copy => "复制",
        };
        let active = match b {
            SkipHistory => s.skip_history,
            Vertical => !s.horizontal,
            Horizontal => s.horizontal,
            Adjust => s.adjusting,
            _ => false,
        };
        let enabled = s.enabled(b);
        let hover = enabled && s.hover == Some(b);
        let pressed = hover && s.pressed == Some(b);
        let primary = matches!(b, Toggle | Copy);
        let foreground = if primary {
            self.surface(
                r,
                10,
                if !enabled {
                    0x604a2d
                } else if pressed {
                    0xcf9241
                } else if hover {
                    0xf7b152
                } else {
                    ACCENT
                },
            );
            if enabled { 0x000000 } else { 0x101012 }
        } else {
            if active || hover {
                self.surface(
                    r,
                    10,
                    if !enabled {
                        0x363639
                    } else if pressed {
                        0x555559
                    } else if active {
                        0x47474a
                    } else {
                        0x303033
                    },
                );
            }
            if !enabled {
                if matches!(b, Vertical | Horizontal | Adjust) {
                    0x818185
                } else {
                    0x5e5e60
                }
            } else if active || hover {
                0xffffff
            } else if b == Close {
                0xbbbbbb
            } else {
                0xdddddd
            }
        };
        let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        match b {
            Close => self.icon(b, cx, cy, foreground),
            Toggle | SkipHistory | Undo => self.font(1, || self.label(r, label, foreground, DT_CENTER)),
            _ if platform_win::locale::current() == platform_win::locale::Language::English => {
                let width = (r.right - r.left - 29).min(tr(label).len() as i32 * 8 + 10);
                let left = cx - (width + 18) / 2;
                self.icon(b, left + 7, cy, foreground);
                self.label(rect(left + 18, r.top, width, r.bottom - r.top), label, foreground, DT_CENTER);
            }
            _ => {
                self.icon(b, cx - 14, cy, foreground);
                self.label(
                    rect(cx - 4, r.top, 28, r.bottom - r.top),
                    label,
                    foreground,
                    DT_CENTER,
                );
            }
        }
    }

    fn preview(&self, s: &State) {
        self.surface(rect(21, 63, 378, 258), 10, LINE);
        self.surface(rect(22, 64, 376, 256), 9, 0x111111);
        let Some(p) = s.preview.as_ref().filter(|p| {
            p.width > 0
                && p.height > 0
                && i64::from(p.width) * i64::from(p.height) == (p.bgra.len() / 4) as i64
        }) else {
            self.label(rect(22, 64, 376, 256), "等待开始", 0x707078, DT_CENTER);
            return;
        };
        let dest = self.dpi.bounds(rect(22, 64, 376, 256));
        let scale = (f64::from(dest.right - dest.left) / f64::from(p.width))
            .min(f64::from(dest.bottom - dest.top) / f64::from(p.height))
            .min(f64::from(self.dpi.0) / 96.);
        let w = (f64::from(p.width) * scale).round().max(1.) as i32;
        let h = (f64::from(p.height) * scale).round().max(1.) as i32;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as _,
                biWidth: p.width,
                biHeight: -p.height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            SetStretchBltMode(self.dc, HALFTONE);
            SetBrushOrgEx(self.dc, 0, 0, null_mut());
            StretchDIBits(
                self.dc,
                (dest.left + dest.right - w) / 2,
                (dest.top + dest.bottom - h) / 2,
                w,
                h,
                0,
                0,
                p.width,
                p.height,
                p.bgra.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            if !s.running && !s.sampling && let Some(seam)=s.seam {
                let length=if s.horizontal {s.width} else {s.height};
                let (x,y)=((dest.left+dest.right-w)/2,(dest.top+dest.bottom-h)/2);
                let thick=self.dpi.px(2).max(1);
                let at=|span:i32| ((seam*span as usize)/length.max(1)) as i32;
                let line=if s.horizontal {
                    rect(x+at(w).min((w-thick).max(0)),y,thick.min(w),h)
                } else {
                    rect(x,y+at(h).min((h-thick).max(0)),w,thick.min(h))
                };
                SetDCBrushColor(self.dc, color(if seam==0 || seam==length {0xc0c0c0} else {ACCENT}));
                FillRect(self.dc,&line,GetStockObject(DC_BRUSH));
            }
        }
    }

    fn draw(&self, hwnd: HWND, s: &State) {
        unsafe {
            SelectObject(self.dc, GetStockObject(DC_BRUSH));
            SelectObject(self.dc, GetStockObject(NULL_PEN));
            SetBkMode(self.dc, TRANSPARENT as _);
        }
        self.surface(rect(0, 0, 420, 570), 0, BG);
        self.surface(FRAME, 18, 0x37373a);
        self.surface(rect(9, 9, 402, 552), 17, BG);
        self.surface(rect(9, 52, 402, 1), 0, LINE);
        self.surface(rect(9, 507, 402, 1), 0, LINE);
        if s.running {
            self.surface(rect(18, 21, 19, 19), 10, 0x1d3024);
        }
        self.surface(
            rect(23, 26, 9, 9),
            5,
            if s.running { 0x34c759 } else { 0x8e8e93 },
        );
        self.font(0, || {
            self.label(rect(41, 9, 162, 43), "长截图", 0xf5f5f5, DT_LEFT)
        });
        self.surface(rect(21, 385, 378, 38), 10, EDIT);
        self.font(2, || {
            self.preview(s);
            self.label(rect(23, 339, 374, 20), &s.status, 0xd7d7da, DT_LEFT);
            for (button, r) in BUTTONS {
                self.button(s, button, r);
            }
        });
        self.font(3, || {
            let confidence = if s.count == 0 {
                "--".to_owned()
            } else {
                format!("{}%", s.confidence)
            };
            self.label(
                rect(23, 359, 225, 18),
                &format!("{} × {}", s.width, s.height),
                MUTED,
                DT_LEFT,
            );
            self.label(
                rect(260, 359, 94, 18),
                &platform_win::tr_format!("{} 段", "{} parts", "{} 段", s.count),
                MUTED,
                DT_RIGHT,
            );
            self.label(rect(366, 359, 31, 18), &confidence, MUTED, DT_RIGHT);
        });
        self.font(4, || {
            for (id, x) in INPUTS {
                let focused = unsafe { GetFocus() == GetDlgItem(hwnd, id) };
                let enabled = s.count > 0 && !s.running && !s.busy;
                self.label(
                    rect(x - 33, 426, 29, 39),
                    if id == 71 { "裁前" } else { "裁后" },
                    MUTED,
                    DT_RIGHT,
                );
                self.surface(
                    rect(x, 432, 66, 28),
                    10,
                    if focused {
                        ACCENT
                    } else if enabled {
                        0x353537
                    } else {
                        0x242427
                    },
                );
                self.surface(
                    rect(x + 1, 433, 64, 26),
                    9,
                    if enabled { EDIT } else { DISABLED },
                );
            }
            self.label(rect(306, 426, 20, 39), "px", MUTED, DT_LEFT);
        });
    }
}

pub(super) fn paint(hwnd: HWND, s: &State) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let target = BeginPaint(hwnd, &mut ps);
        if !target.is_null() {
            let dpi = Dpi::of(hwnd);
            let (w, h) = (dpi.px(420), dpi.px(570));
            let painted = BUFFER.with(|slot| {
                let mut buffer = slot.try_borrow_mut().ok()?;
                if buffer.as_ref().is_none_or(|b| b.paint.dpi.0 != dpi.0) {
                    *buffer = Buffer::new(target, dpi);
                }
                let paint = &buffer.as_ref()?.paint;
                paint.draw(hwnd, s);
                (BitBlt(target, 0, 0, w, h, paint.dc, 0, 0, SRCCOPY) != 0).then_some(())
            });
            if painted.is_none() {
                let saved = SaveDC(target);
                Paint {
                    dc: target,
                    dpi,
                    fonts: [null_mut(); 5],
                }
                .draw(hwnd, s);
                RestoreDC(target, saved);
            }
        }
        EndPaint(hwnd, &ps);
    }
}
