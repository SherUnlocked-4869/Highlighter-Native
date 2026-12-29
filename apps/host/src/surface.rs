// Only the editor keeps a full screen. Each pin owns its cropped DIB on the message thread.
#[cfg(test)]
mod capture_probe;
#[cfg(test)]
pub(crate) fn paint_sample(name: &str, width: i32, height: i32, paint: impl FnOnce(HDC)) {
    // No window, desktop capture or clipboard. An explicit opt-in writes the
    // test bitmap to a new file under the repository's scratch directory.
    let area = Area {
        x: 0,
        y: 0,
        w: width,
        h: height,
    };
    let mut target = Canvas::allocate_dib(area, BitmapSource::Fill(255)).unwrap();
    target.selection = area;
    paint(target.dc);
    if let Ok(folder) = std::env::var("HIGHLIGHTER_TEST_RENDER_DIR") {
        assert!(folder.starts_with(".tmp-") && !folder.contains(['/', '\\', ':']));
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(folder);
        let file = std::fs::File::create_new(path.join(format!("{name}.png"))).unwrap();
        let snapshot = dib::Snapshot::render(&target).unwrap();
        save::encode_png(&snapshot, std::io::BufWriter::new(file)).unwrap();
    }
}
mod convert;
mod dib;
pub(super) mod drafts;
mod edges;
mod editor;
pub(crate) mod export;
pub mod gallery;
mod ime;
mod live;
pub(super) mod long;
mod long_view;
mod mask;
mod monitor_choice;
pub(super) mod modes;
mod ocr;
mod output_style;
#[cfg(feature = "session-probe")]
pub(crate) mod overlap;
mod pin;
mod pin_snapshot;
pub(super) use ocr::{READY as OCR_READY, complete as complete_ocr};
pub(super) use pin::{
    RECOVER as PIN_RECOVER, locate,
    recovery::{active as recovery_active, recover_all, recover_one, through_pins},
    toggle_pins,
};
mod pointer;
mod precision;
mod privacy;
mod probe;
pub(super) mod qr;
mod reannotate;
mod record;
pub(super) use record::cancel_probe as cancel_region_probe;
pub(super) use reannotate::open_history;
mod resize;
mod save;
mod session;
mod share;
mod shutter;
mod smart;
pub(super) mod split;
mod viewer;
mod zoom;
pub(super) use dib::Snapshot;
pub(crate) use editor::UiText;
use editor::{Action, Editor, Tool};
pub(super) use export::finish_export;
mod placement;
pub use edges::edges;
use platform_win::{
    locale::{pick, tool_label as tr},
    secondary, wide,
};
use std::{cell::RefCell, collections::HashMap, ptr::null_mut};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{DataExchange::*, LibraryLoader::*},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::w,
};

#[derive(Clone, Copy, Default, Debug, PartialEq, Hash)]
struct Area {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}
type Pt = (i32, i32);

// Shared hit priority only. Each surface places and sizes its own grips.
const HANDLE_DIRECTIONS: [Pt; 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (-1, 0),
    (1, 0),
    (-1, 1),
    (0, 1),
    (1, 1),
];
fn area(a: Pt, b: Pt, bounds: Area) -> Area {
    let x = a.0.min(b.0).clamp(0, bounds.w);
    let y = a.1.min(b.1).clamp(0, bounds.h);
    Area {
        x,
        y,
        w: a.0.max(b.0).clamp(x, bounds.w) - x,
        h: a.1.max(b.1).clamp(y, bounds.h) - y,
    }
}

struct Canvas {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    screen: Area,    // Physical window bounds, including any explicit pin zoom.
    selection: Area, // Source pixels. Pins retain their original flattened crop.
    zoom: zoom::Zoom,
    notices: Notices,
    anchor: Option<Pt>,
    smart: Option<Box<smart::Regions>>,
    editor: Editor,
    output_panel: Option<output_style::Panel>,
    // Decorated pins own a single premultiplied DIB for display and export.
    premultiplied: bool,
    editing: bool,
    pinned: bool,
    pass: pin::Mode,
    caption: Vec<u16>,
    paints: u64,
}
impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}
thread_local! {static CANVASES: RefCell<HashMap<HWND,Canvas>>=RefCell::new(HashMap::new());}

// Redraw captions in place. Never rebuild a pin, change its input mode or
// replace the editor's source DIB just to change interface language.
pub(crate) fn refresh_language() {
    long::refresh_language();
    CANVASES.with(|slot| {
        let Ok(all) = slot.try_borrow() else { return };
        for (&hwnd, canvas) in all.iter() {
            unsafe {
                InvalidateRect(hwnd, null_mut(), 0);
                if !canvas.pinned && canvas.editor.tool == Tool::Watermark {
                    editor::watermark::refresh_language(hwnd);
                }
                let badge = canvas.editor.pin.badge;
                if !badge.is_null() {
                    InvalidateRect(badge, null_mut(), 0);
                }
            }
        }
    });
}

#[derive(Clone, Copy)]
enum BitmapSource<'a> {
    Screen,
    Blit(HDC),
    Pixels(&'a [u8], bool),
    Fill(u8),
}

impl Canvas {
    fn desktop(area: Area, quiet: bool) -> Result<Self, &'static str> {
        let hidden = if quiet {
            None
        } else {
            crate::home::hide_for_capture()?
        };
        Self::frozen(area, quiet, hidden)
    }

    fn frozen(
        area: Area,
        quiet: bool,
        hidden: Option<crate::home::HiddenHome>,
    ) -> Result<Self, &'static str> {
        if !quiet && !placement::full_display(area) {
            return Err("显示器配置已变化，请重新截图");
        }
        let pointer = (!quiet).then(|| pointer::Pointer::capture(area)).flatten();
        let mut canvas = Self::allocate(area, None).ok_or("无法截取当前屏幕")?;
        if hidden.as_ref().is_some_and(crate::home::HiddenHome::visible) {
            return Err("主界面已重新显示，已取消截图");
        }
        canvas.editor.hidden_home = hidden;
        canvas.editor.pointer = pointer;
        Ok(canvas)
    }

    fn allocate(screen: Area, source: Option<HDC>) -> Option<Self> {
        Self::allocate_dib(
            screen,
            source.map_or(BitmapSource::Screen, BitmapSource::Blit),
        )
    }

    fn allocate_dib(screen: Area, source: BitmapSource<'_>) -> Option<Self> {
        let Area { x, y, w, h } = screen;
        if w <= 0
            || h <= 0
            || i64::from(w) * i64::from(h) > 33_554_432
            || (matches!(source, BitmapSource::Screen) && !placement::on_display(screen))
            || matches!(source, BitmapSource::Pixels(bytes,_) if bytes.len() != (w * h * 4) as usize)
        {
            return None;
        }
        unsafe {
            let desktop = GetDC(null_mut());
            if desktop.is_null() {
                return None;
            }
            let dc = CreateCompatibleDC(desktop);
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as _,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = null_mut();
            let bmp = CreateDIBSection(desktop, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            let old = SelectObject(dc, bmp);
            let ok = !old.is_null()
                && !bits.is_null()
                && match source {
                    BitmapSource::Pixels(bytes, _) => {
                        std::ptr::copy_nonoverlapping(
                            bytes.as_ptr(),
                            bits.cast::<u8>(),
                            bytes.len(),
                        );
                        true
                    }
                    BitmapSource::Fill(value) => {
                        bits.cast::<u8>().write_bytes(value, (w * h * 4) as usize);
                        true
                    }
                    BitmapSource::Blit(from) => BitBlt(dc, 0, 0, w, h, from, x, y, SRCCOPY) != 0,
                    BitmapSource::Screen => {
                        BitBlt(dc, 0, 0, w, h, desktop, x, y, SRCCOPY | CAPTUREBLT) != 0
                    }
                };
            ReleaseDC(null_mut(), desktop);
            let result = Self {
                dc,
                bmp,
                old,
                screen,
                selection: Area::default(),
                zoom: zoom::Zoom::default(),
                notices: Notices::default(),
                anchor: None,
                smart: None,
                editor: Editor::default(),
                output_panel: None,
                premultiplied: matches!(source, BitmapSource::Pixels(_, true)),
                editing: false,
                pinned: false,
                pass: pin::Mode::default(),
                caption: vec![],
                paints: 0,
            };
            if !ok {
                return None;
            }
            GdiFlush();
            if !result.premultiplied && !matches!(source, BitmapSource::Fill(_)) {
                for pixel in std::slice::from_raw_parts_mut(bits.cast::<u32>(), (w * h) as usize) {
                    *pixel |= 0xff000000;
                }
            }
            Some(result)
        }
    }
    // Keep the display layers together. A buffered repaint presents them only
    // after the source, dimming, redactions and controls have all been drawn.
    fn paint_layers(&mut self, hwnd: HWND, dc: HDC, dirty: RECT) -> Option<&'static str> {
        let notice = self.paint_canvas(hwnd, dc, dirty);
        editor::watermark::paint_shell(self, dc);
        if self.pinned && self.pass == pin::Mode::Through {
            locate::paint(hwnd, dc, self);
        }
        if let Some(panel) = &mut self.editor.palette {
            panel.paint(dc, &self.editor.toolbar_theme);
        }
        if let Some(panel) = &self.editor.chooser {
            panel.paint(dc, &self.editor);
        }
        notice
    }

    fn paint_canvas(&mut self, hwnd: HWND, dc: HDC, dirty: RECT) -> Option<&'static str> {
        unsafe {
            if !long_view::paint(self, dc) {
                // Do not leave an unmasked base image in the dirty region
                // if painting any annotation failed.
                FillRect(dc, &dirty, GetStockObject(BLACK_BRUSH));
                self.editor.status = Some("标注绘制失败，已隐藏画面");
            }
            self.toolbar(dc);
            if let Some(panel) = &self.output_panel {
                panel.paint(dc, self);
            }
            if self.pinned && self.pass.interactive() {
                self.editor.recognition.dpi =
                    windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96) as i32;
                self.editor
                    .recognition
                    .paint(dc, self.screen, self.selection, self.pin_view(), self.dc);
            }
            if self.pinned {
                pin::paint_frame(hwnd, dc, self.screen);
                live::paint(hwnd, dc, self);
            }
            if self.editor.reedit.is_some() {
                // The transparent area outside this editor's image is
                // not part of the window region. Anchor notices inside.
                let view = self.image_view();
                let saved = SaveDC(dc);
                if saved != 0 {
                    OffsetViewportOrgEx(dc, view.x, view.y, null_mut());
                    let notice = self.notices.paint(dc, view, 4, self.editor.status);
                    RestoreDC(dc, saved);
                    return notice;
                }
            } else {
                let notice = self.notices.paint(
                    dc,
                    self.screen,
                    if self.pinned { 4 } else { 48 },
                    self.editor.status,
                );
                if self.pinned {
                    zoom::paint_badge(hwnd, dc, self);
                }
                return notice;
            }
            None
        }
    }

    fn draw_guide(&self, dc: HDC, a: Area) {
        let screens = monitor_choice::visible(self);
        if screens.is_some_and(|choice| {
            choice.paint(dc, self.screen, self.editor.strip_dpi, &self.editor.toolbar_theme)
        }) {
            return;
        }
        // Probe instructions share the strip and the readout follows the sampled pixel.
        if self.editing && self.editor.sampling.is_some() {
            return;
        }
        let label = if self.editing && self.editor.direct_toolbar() {
            if self.editor.adjusting.is_none() {
                // Size and history share the metadata row beside the crop.
                return;
            }
            let adjust = pick("松开确认    Esc 取消调整", "Release to apply    Esc to cancel", "放開確認    Esc 取消調整");
            wide(&format!("{} × {}    {adjust}", a.w, a.h))
        } else if self.editing {
            let adjust = if self.editor.tool == Tool::Select && self.editor.marked() {
                pick("拖动标注或手柄调整    Delete 删除", "Drag marks or handles    Delete to remove", "拖曳標註或控點調整    Delete 刪除")
            } else if self.editor.adjusting.is_some() {
                pick("松开确认    Esc 取消调整", "Release to apply    Esc to cancel", "放開確認    Esc 取消調整")
            } else if self.editor.marked() {
                pick("Esc 退出", "Esc to exit", "Esc 退出")
            } else if self.editor.auto_action == Some(Action::ImageTranslate) {
                tr("调整范围后点击「图片翻译」    F6 重选    Esc 取消")
            } else {
                pick("拖边角调整    Ctrl+拖动移动    Esc 退出", "Drag edges to resize    Ctrl+drag to move    Esc to exit", "拖曳邊角調整    Ctrl+拖曳移動    Esc 退出")
            };
            wide(&platform_win::tr_format!(
                "{} × {}    {adjust}    F8 文字定位    Shift+单击 新增文字    F2 画笔    F3 矩形    F4 箭头    F5 遮挡    F6 重选    F7 隐藏工具    Ctrl+Shift+I 收图    Ctrl+Shift+O 收录识字    Ctrl+C 复制    Ctrl+S 保存",
                "{} × {}    {adjust}    F8 Text    Shift+click Add text    F2 Pen    F3 Rect    F4 Arrow    F5 Mask    F6 Reselect    F7 Hide tools    Ctrl+Shift+I Collect    Ctrl+Shift+O OCR    Ctrl+C Copy    Ctrl+S Save",
                "{} × {}    {adjust}    F8 文字定位    Shift+按一下 新增文字    F2 畫筆    F3 矩形    F4 箭頭    F5 遮擋    F6 重選    F7 隱藏工具    Ctrl+Shift+I 收圖    Ctrl+Shift+O 收錄文字    Ctrl+C 複製    Ctrl+S 儲存",
                a.w, a.h
            ))
        } else {
            let action = tr(match self.editor.auto_action {
                Some(Action::Ocr) => "框选后在本机识字    Esc 取消",
                Some(Action::Todo) => "框选后在本机识字并预览待办    Esc 取消",
                Some(Action::Translate) => "框选后发送识别文字和翻译指令    Esc 取消",
                Some(Action::ImageTranslate) => "拖动框选后发送图片翻译    Esc 取消",
                Some(Action::Table) => "拖动框选后识别表格    Esc 取消",
                Some(Action::Qr) => "拖动框选后识别二维码    Esc 取消",
                Some(Action::Long) => "拖动框选后开始长截图    Esc 取消",
                Some(Action::Copy) => "拖动框选后复制    Esc 取消",
                Some(Action::Pin) => "拖动框选后贴图    Esc 取消",
                Some(Action::Save) if self.editor.fast_save == Some(true) => {
                    "拖动框选后快速保存    Esc 取消"
                }
                Some(Action::Save) => "拖动框选后另存为    Esc 取消",
                _ => {
                    "拖动框选    Ctrl+A 全屏    方向键微调    Shift+方向键调整大小    回车复制    Ctrl+Shift+I 收图    Ctrl+Shift+O 收录识字    Ctrl+C 复制    Ctrl+Shift+C 标记跳过历史    Esc 退出"
                }
            });
            if self.smart.is_some() {
                let snap = pick(
                    "单击选择    滚轮切换区域",
                    "Click to select    Wheel to change region",
                    "按一下選取    滾輪切換區域",
                );
                if let Some(choice) = screens {
                    let keys = pick(
                        "Tab 切屏    Esc 退出",
                        "Tab Switch display    Esc Exit",
                        "Tab 切換螢幕    Esc 退出",
                    );
                    wide(&format!("{}    {keys}    {snap}    {action}", choice.label()))
                } else {
                    wide(&format!("{snap}    {action}"))
                }
            } else {
                wide(action)
            }
        };
        unsafe {
            dib::select_caption_font(dc);
            SetBkColor(dc, 0x302118);
            SetTextColor(dc, 0xffffff);
            TextOutW(dc, 18, 18, label.as_ptr(), label.len() as i32 - 1);
        }
    }

    fn draw(&self, dc: HDC, crop: bool) -> bool {
        let a = if crop { self.selection } else { self.preview() };
        unsafe {
            let copied = if crop || self.pinned {
                BitBlt(dc, 0, 0, a.w, a.h, self.dc, a.x, a.y, SRCCOPY) != 0
            } else {
                mask::paint(self, dc, a)
            };
            if !copied {
                return false;
            }
            let saved = SaveDC(dc);
            if saved == 0 {
                return false;
            }
            if !crop && !self.editor.hide_tools {
                if !self.editor.whiteboard || !self.editing {
                    self.draw_guide(dc, a);
                }
                SelectObject(dc, GetStockObject(DC_PEN));
                SetDCPenColor(dc, self.editor.overlay.outline);
                SelectObject(dc, GetStockObject(NULL_BRUSH));
                if a.w > 0 && a.h > 0 {
                    Rectangle(dc, a.x, a.y, a.x + a.w, a.y + a.h);
                }
                if let Some(start) = self.anchor
                    && self.smart.as_ref().is_none_or(|s| s.current().is_none())
                {
                    self.magnify(dc, start);
                } else if self.adjustable() {
                    self.handles(dc, a);
                }
            }
            let ok = (!crop && !self.editing) || self.editor.paint_from(dc, self.dc, a, crop);
            RestoreDC(dc, saved) != 0 && ok
        }
    }
}

// Keep the save error readable even if the panel replies on the next message.
// Notices belong to one live window and never enter the snapshot paint path.
#[derive(Default)]
struct Notices {
    save_error: Option<&'static str>,
    forwarded: Option<&'static str>,
    redactions: usize,
}

impl Notices {
    fn fits(area: Area, y: i32, size: SIZE) -> bool {
        size.cx > 0 && size.cy > 0 && size.cx <= area.w - 4 && size.cy <= area.h - y
    }

    fn paint(
        &mut self,
        dc: HDC,
        area: Area,
        mut y: i32,
        status: Option<&'static str>,
    ) -> Option<&'static str> {
        let mut fallback = None;
        for text in [self.save_error, status].into_iter().flatten() {
            let label = if text == privacy::APPLIED {
                let count = self.redactions;
                wide(&platform_win::tr_format!(
                    "已涂抹 {count} 处，请复核 · Ctrl+Z 撤销",
                    "Redacted {count} regions. Review before sharing · Ctrl+Z to undo",
                    "已塗抹 {count} 處，請複核 · Ctrl+Z 復原"
                ))
            } else {
                wide(tr(text))
            };
            let n = label.len() as i32 - 1;
            let mut size = SIZE::default();
            unsafe {
                dib::select_caption_font(dc);
                SetBkColor(dc, 0x302118);
                SetTextColor(dc, 0xffffff);
                if GetTextExtentPoint32W(dc, label.as_ptr(), n, &mut size) != 0
                    && Self::fits(area, y, size)
                    && TextOutW(dc, 4, y, label.as_ptr(), n) != 0
                {
                    y += size.cy + 2;
                } else {
                    fallback.get_or_insert(text);
                }
            }
        }
        let previous = std::mem::replace(&mut self.forwarded, fallback);
        fallback.filter(|&text| previous != Some(text))
    }
}

const FEEDBACK: usize = 101;
const PIN_PRESS: usize = 103;
const SHIFT_HELD: usize = 0x0004; // MK_SHIFT for mouse messages
const CTRL_HELD: usize = 0x0008; // MK_CONTROL for mouse messages
struct CopyPress {
    snapshot: (u32, HWND),
    private: bool,
}

fn transfer(action: Action) -> bool {
    matches!(action, Action::Collect | Action::Recognize)
}

fn output(action: Action) -> bool {
    matches!(
        action,
        Action::Copy
            | Action::Save
            | Action::SavePng
            | Action::SaveCopy
            | Action::Pin
            | Action::PinCopy
            | Action::LivePin
            | Action::Split
            | Action::Qr
            | Action::Long
            | Action::RecordRegion
            | Action::Document
            | Action::Privacy
            | Action::ReviewCopy
            | Action::Annotate
            | Action::CopyMarked
            | Action::SaveMarked
            | Action::Convert(_)
            | Action::Ocr
            | Action::Todo
            | Action::Translate
            | Action::ImageTranslate
            | Action::CopyText
            | Action::Pdf
            | Action::Table
            | Action::Close
    ) || transfer(action)
}

fn allow_press(action: Action, msg: u32, foreground: bool) -> bool {
    !(output(action) || action == Action::CopyContrast) || (msg == WM_LBUTTONDOWN && foreground)
}

fn allow_release(action: Action, captured: bool, foreground: bool) -> bool {
    !(output(action) || action == Action::CopyContrast) || (captured && foreground)
}

fn first_press(lp: isize) -> bool {
    lp & (1 << 30) == 0
}

fn cancel_intent(editor: &mut Editor, msg: u32) {
    match msg {
        WM_IME_STARTCOMPOSITION => editor.composing = true,
        WM_IME_ENDCOMPOSITION | WM_KILLFOCUS | WM_INPUTLANGCHANGE => editor.composing = false,
        _ => {}
    }
    editor.cancel();
}

fn interrupt(hwnd: HWND, msg: u32) {
    unsafe {
        KillTimer(hwnd, PIN_PRESS);
    }
    update(hwnd, |c| {
        c.zoom.interrupt();
        c.editor.recognition.cancel_peek();
        let erased_mark = c
            .editor
            .pin
            .long
            .as_mut()
            .is_some_and(|view| view.interrupt());
        if c.anchor.take().is_some() {
            c.selection = Area::default();
            if let Some(s) = &mut c.smart {
                s.reset(hwnd);
            }
            unsafe {
                InvalidateRect(hwnd, null_mut(), 0);
            }
        }
        if c.editor.busy() || erased_mark {
            unsafe {
                InvalidateRect(hwnd, null_mut(), 0);
            }
        }
        cancel_intent(&mut c.editor, msg);
    });
    // ReleaseCapture may synchronously deliver WM_CAPTURECHANGED.
    if msg != WM_CAPTURECHANGED && unsafe { GetCapture() } == hwnd {
        unsafe {
            ReleaseCapture();
        }
    }
}

fn execute(hwnd: HWND, action: Action) {
    dispatch(hwnd, action, None, false)
}

fn archive_pin(
    hwnd: HWND,
    action: Action,
    source: gallery::Source,
    revision: Option<gallery::Revision>,
) -> Option<pin_snapshot::Initial> {
    // An explicit OCR-to-task request only needs temporary, masked pixels.
    if matches!(action, Action::LivePin | Action::Todo) || !gallery::enabled() {
        return None;
    }
    let (image, initial) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd).filter(|c| c.pinned && !c.editor.skip_history)?;
        pin_snapshot::archive(c, action, source, revision.is_some())
    })?;
    gallery::Writes::history(source)
        .with_revision(revision)
        .submit(gallery::Frame::Image(image));
    initial
}

fn dispatch(hwnd: HWND, action: Action, copy_start: Option<(u32, HWND)>, private_copy: bool) {
    let Some((skip, whiteboard)) = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd).filter(|c| {
            c.editing
                && !reannotate::reflow::blocked(c)
                && c.pass.interactive()
                && !c.editor.composing
                && !c.editor.busy()
                && (!(output(action) || transfer(action) || action == Action::SkipHistory)
                    || !reannotate::saving(c))
                && (!c.pinned
                    || matches!(
                        action,
                        Action::Copy
                            | Action::Save
                            | Action::Ocr
                            | Action::Todo
                            | Action::Proofread
                            | Action::Translate
                            | Action::ImageTranslate
                            | Action::Table
                            | Action::Annotate
                            | Action::ScanText
                            | Action::CopyMarked
                            | Action::SaveMarked
                            | Action::Split
                            | Action::Qr
                            | Action::CopyText
                            | Action::PlainText
                            | Action::OriginalImage
                            | Action::InlineTranslation
                            | Action::ImageScale
                            | Action::UnshownText
                            | Action::HideText
                    )
                    || transfer(action))
        })?;
        Some((c.editor.skip_history, c.editor.whiteboard))
    }) else {
        return;
    };
    let private_copy = private_copy || skip;
    if !matches!(
        action,
        Action::Sample
            | Action::Compare
            | Action::CopyContrast
            | Action::Measure
            | Action::More
            | Action::SkipHistory
    ) {
        update(hwnd, |c| {
            if c.editor.sampling.take().is_some() {
                unsafe {
                    InvalidateRect(hwnd, null_mut(), 0);
                }
            }
        });
    }
    if output(action) {
        update(hwnd, output_style::enforce_budget);
    }
    let history_edit = matches!(
        action,
        Action::Copy | Action::Pin | Action::PinCopy | Action::Ocr
    ) && reannotate::history(hwnd);
    let revision = if history_edit
        && !skip
        && action != Action::Ocr
        && !(action == Action::Copy && private_copy)
        && gallery::enabled()
    {
        match reannotate::revision(hwnd) {
            Ok(plan) => plan,
            Err(message) => {
                update(hwnd, |c| c.editor.status = Some(message));
                unsafe {
                    InvalidateRect(hwnd, null_mut(), 0);
                }
                return;
            }
        }
    } else {
        None
    };
    let source = if history_edit {
        gallery::Source::History
    } else if whiteboard {
        gallery::Source::Canvas
    } else {
        gallery::Source::Region
    };
    if (output(action) || transfer(action)) && !live::allow(hwnd, action) {
        return;
    }
    if matches!(action, Action::Pin | Action::PinCopy | Action::Copy)
        && reannotate::confirm(hwnd, action, copy_start, private_copy)
    {
        return;
    }
    if matches!(action, Action::Ocr | Action::Translate | Action::Annotate | Action::Todo)
        && reannotate::recognize(hwnd, action, private_copy)
    {
        return;
    }
    if !transfer(action) {
        session::changed(hwnd);
    } else if session::waiting() {
        return;
    }
    unsafe {
        match action {
            Action::Pick(Tool::Watermark) => {
                update(hwnd, |c| c.editor.start_watermark(c.selection))
            }
            Action::Pick(tool) => update(hwnd, |c| c.editor.pick(tool)),
            Action::Palette => {
                editor::palette::open(hwnd);
                return;
            }
            Action::Arrange | Action::More | Action::ConvertMenu | Action::Options(_) => {
                // The chosen action invalidates its own image and controls.
                // Dismissing a native menu leaves the document untouched.
                editor::menu(hwnd, action);
                return;
            }
            Action::OutputStyle => output_style::toggle(hwnd),
            Action::Color(_)
            | Action::Width(_)
            | Action::Param(_)
            | Action::Delete
            | Action::Layer(_)
            | Action::Undo
            | Action::Redo
            | Action::SkipHistory => {
                update(hwnd, |c| c.edit_command(hwnd, action));
                return;
            }
            Action::Close => {
                reannotate::close(hwnd);
                return;
            }
            Action::Sample | Action::Compare | Action::Measure => {
                update(hwnd, |c| c.switch_probe(action))
            }
            Action::CopyContrast => {
                probe::copy_color(hwnd, copy_start, true, private_copy);
                return;
            }
            Action::Privacy | Action::ReviewCopy => {
                if session::foreground(hwnd) {
                    privacy::start(hwnd, action == Action::ReviewCopy);
                }
                return;
            }
            Action::Split => {
                if session::foreground(hwnd) {
                    split::start(hwnd);
                }
                return;
            }
            Action::ImageTranslate => {
                if session::foreground(hwnd) {
                    split::image_translation(hwnd);
                }
                return;
            }
            Action::Document => {
                if session::foreground(hwnd) {
                    split::document(hwnd);
                }
                return;
            }
            Action::Convert(html) => {
                if session::foreground(hwnd) {
                    convert::start(hwnd, html);
                }
                return;
            }
            Action::Qr => {
                if session::foreground(hwnd) {
                    qr::start(hwnd);
                }
                return;
            }
            Action::Long => {
                if session::foreground(hwnd)
                    && CANVASES.with_borrow(|all| {
                        all.get(&hwnd)
                            .is_some_and(|c| !c.pinned && c.editor.reedit.is_none())
                    })
                {
                    long::start(hwnd);
                }
                return;
            }
            Action::RecordRegion => {
                if session::foreground(hwnd)
                    && CANVASES.with_borrow(|all| {
                        all.get(&hwnd).is_some_and(|c| {
                            !c.pinned
                                && !c.editor.whiteboard
                                && c.editor.reedit.is_none()
                                && c.editing
                                && c.pass.interactive()
                                && c.selection.w > 0
                                && c.selection.h > 0
                        })
                    })
                {
                    record::start(hwnd);
                }
                return;
            }
            Action::Table => {
                if session::foreground(hwnd) {
                    export::table(hwnd);
                }
                return;
            }
            Action::Pdf => {
                if session::foreground(hwnd) {
                    export::pdf(hwnd);
                }
                return;
            }
            Action::Recognize => session::start(hwnd),
            Action::Collect => session::collect(hwnd),
            Action::SavePng | Action::SaveCopy => {
                if session::foreground(hwnd) && reannotate::history(hwnd) {
                    if action == Action::SaveCopy {
                        reannotate::save_history(hwnd, false, true);
                    } else {
                        export::save_png_as(hwnd);
                    }
                }
                return;
            }
            Action::Save | Action::Copy => {
                if !session::foreground(hwnd) {
                    return;
                }
                if action == Action::Save {
                    if reannotate::history(hwnd) {
                        reannotate::save_history(hwnd, false, false);
                    } else {
                        export::start(hwnd);
                    }
                    return;
                }
                let prior = copy_start
                    .unwrap_or_else(|| (GetClipboardSequenceNumber(), GetClipboardOwner()));
                let mut write = None;
                let packed = if prior.0 == 0 && !platform_win::clipboard_unchanged(prior) {
                    Err("无法核对剪贴板，未复制")
                } else {
                    CANVASES
                        .with_borrow(|all| {
                            let c = all.get(&hwnd)?;
                            if private_copy || c.pinned {
                                return long_view::pack(c);
                            }
                            let plan = gallery::Writes::for_copy(GetWindow(hwnd, GW_OWNER), source)
                                .with_revision(revision);
                            if !plan.needed() {
                                return long_view::pack(c);
                            }
                            let image = Snapshot::finished(c)?;
                            let packed = dib::Packed::pack_ref(&image)?;
                            write = Some((plan, gallery::Frame::Image(image.into())));
                            Some(packed)
                        })
                        .ok_or("未复制，无法生成图片")
                };
                // EmptyClipboard may dispatch more messages; release the canvas borrow first.
                let result = packed.and_then(|dib| dib.publish(hwnd, prior, private_copy));
                if result.is_ok()
                    && let Some((plan, frame)) = write
                {
                    plan.submit(frame);
                }
                if result.is_ok() && placement::current(hwnd).is_some_and(|(_, pinned)| !pinned) {
                    DestroyWindow(hwnd);
                    return;
                }
                update(hwnd, |c| {
                    c.editor.status = Some(match result {
                        Ok(()) if private_copy => "已复制图片并标记跳过历史",
                        Ok(()) => "图片已复制",
                        Err(message) => message,
                    })
                });
                SetTimer(hwnd, FEEDBACK, 2200, None);
            }
            Action::Ocr | Action::Translate | Action::Annotate | Action::Todo
                if pin::interactive_id(hwnd).is_some() =>
            {
                ocr::run(hwnd, action);
            }
            Action::Proofread => ocr::proofread(hwnd),
            Action::ScanText | Action::CopyMarked | Action::SaveMarked => {
                ocr::mark_action(hwnd, action)
            }
            Action::CopyText
            | Action::PlainText
            | Action::HideText
            | Action::OriginalImage
            | Action::InlineTranslation
            | Action::UnshownText
            | Action::ImageScale => ocr::action(hwnd, action),
            Action::Pin
            | Action::PinCopy
            | Action::Ocr
            | Action::Todo
            | Action::Translate
            | Action::Annotate
            | Action::LivePin => {
                // Non-activating lab windows use Enter to exercise in-memory pinning.
                if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE == 0
                    && !session::foreground(hwnd)
                {
                    return;
                }
                let binding = if action == Action::LivePin {
                    let Some(source) = live::prepare(hwnd) else {
                        return;
                    };
                    Some(source)
                } else {
                    None
                };
                let mut target = None;
                let prior = copy_start
                    .unwrap_or_else(|| (GetClipboardSequenceNumber(), GetClipboardOwner()));
                update(hwnd, |c| {
                    let a = c.selection;
                    if matches!(action, Action::Pin | Action::PinCopy) && c.editor.output.enabled {
                        if let Some(pin) = Snapshot::finished(c).and_then(|s| s.into_pin(c)) {
                            target = Some((pin, c.bmp));
                        } else {
                            c.editor.status = Some("无法生成成品贴图");
                        }
                        return;
                    }
                    let Some(mut pin) = Canvas::allocate(a, Some(c.dc)) else {
                        c.editor.status = Some("无法创建贴图");
                        return;
                    };
                    let painted =
                        if matches!(action, Action::Ocr | Action::Translate | Action::Annotate | Action::Todo) {
                            c.editor.mask_source(pin.dc, c.dc, a)
                        } else {
                            c.editor.paint_from(pin.dc, c.dc, a, true)
                        };
                    if painted && matches!(action, Action::Pin | Action::PinCopy) {
                        c.stamp_pointer(pin.dc);
                    }
                    if !painted || GdiFlush() == 0 {
                        c.editor.status = Some("无法绘制标注");
                        return;
                    }
                    pin.selection = Area { x: 0, y: 0, ..a };
                    pin.screen = Area {
                        x: c.screen.x + a.x,
                        y: c.screen.y + a.y,
                        ..a
                    };
                    // The visible DIB is flat. The separate editing snapshot
                    // must never retain an unredacted copy of a covered area.
                    pin.editing = true;
                    pin.pinned = true;
                    target = Some((pin, c.bmp));
                });
                if let Some((mut pin, original)) = target {
                    if matches!(action, Action::Pin | Action::PinCopy) {
                        update(hwnd, |c| {
                            reannotate::retain(c, &mut pin);
                            if history_edit {
                                reannotate::place_history_pin(c, &mut pin);
                            }
                        });
                    }
                    pin.editor.skip_history = skip;
                    let area = pin.screen;
                    if matches!(action, Action::Pin | Action::PinCopy) && !history_edit {
                        pin.editor.pin.origin = pin::compare::remember(hwnd, area);
                    }
                    if action == Action::PinCopy {
                        let result = dib::Packed::render(&pin)
                            .ok_or("无法生成剪贴板图片")
                            .and_then(|payload| payload.publish(hwnd, prior, private_copy));
                        if let Err(reason) = result {
                            update(hwnd, |c| c.editor.status = Some(reason));
                            InvalidateRect(hwnd, null_mut(), 0);
                            return;
                        }
                        pin.editor.status = Some("已贴图并复制");
                        SetTimer(hwnd, FEEDBACK, 2200, None);
                    }
                    interrupt(hwnd, WM_CANCELMODE);
                    // Restoring the hidden home can dispatch messages.
                    // Drop the old editor outside the map borrow.
                    let previous = CANVASES.with_borrow_mut(|all| {
                        let c = all.get_mut(&hwnd)?;
                        if c.bmp != original || c.pinned {
                            return None;
                        }
                        pin.notices = std::mem::take(&mut c.notices);
                        Some(std::mem::replace(c, pin))
                    });
                    let Some(previous) = previous else { return };
                    drop(previous);
                    if history_edit && SetWindowRgn(hwnd, null_mut(), 0) == 0 {
                        DestroyWindow(hwnd);
                        crate::tools::surface_notice("无法显示贴图，原历史截图已保留");
                        return;
                    }
                    pin::change(hwnd, pin::Request::Place(area));
                    let first_ocr = if skip {
                        None
                    } else {
                        archive_pin(hwnd, action, source, revision)
                    };
                    if let Some(source) = binding
                        && let Some(id) = pin::interactive_id(hwnd)
                    {
                        live::start(hwnd, id, source);
                    }
                    if matches!(action, Action::Ocr | Action::Translate | Action::Annotate | Action::Todo)
                        && pin::interactive_id(hwnd).is_some()
                    {
                        InvalidateRect(hwnd, null_mut(), 0);
                        UpdateWindow(hwnd);
                        if action == Action::Ocr && !history_edit {
                            ocr::run_capture(hwnd, prior, private_copy, first_ocr);
                        } else if action == Action::Todo {
                            ocr::capture_todo(hwnd);
                        } else {
                            ocr::run(hwnd, action);
                        }
                    }
                }
            }
        }
        InvalidateRect(hwnd, null_mut(), 0);
    }
}
const CLASS: *const u16 = w!("Highlighter.Native.A.Surface");
fn update(hwnd: HWND, f: impl FnOnce(&mut Canvas)) {
    CANVASES.with_borrow_mut(|v| {
        if let Some(c) = v.get_mut(&hwnd) {
            f(c)
        }
    })
}
unsafe extern "system" fn callback(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    if let Some(result) = unsafe { crate::chrome::menu::message(hwnd, msg, wp, lp) } {
        return result;
    }
    if msg == reannotate::reflow::APPLY {
        reannotate::reflow::apply(hwnd);
        return 0;
    }
    if matches!(
        msg,
        WM_KEYDOWN
            | WM_KEYUP
            | WM_CHAR
            | WM_MOUSEMOVE
            | WM_MOUSEWHEEL
            | WM_MOUSEHWHEEL
            | WM_LBUTTONDOWN
            | WM_LBUTTONDBLCLK
            | WM_LBUTTONUP
            | WM_RBUTTONDOWN
            | WM_RBUTTONUP
            | WM_IME_STARTCOMPOSITION
            | WM_CLOSE
    ) && reannotate::reflow::stale(hwnd)
    {
        return 0;
    }
    if record::probe_event(hwnd, msg, wp) || privacy::event(hwnd, msg, wp, lp) {
        return 0;
    }
    if matches!(
        msg,
        WM_LBUTTONDOWN
            | WM_LBUTTONDBLCLK
            | WM_MOUSEMOVE
            | WM_MOUSEWHEEL
            | WM_MOUSEHWHEEL
            | WM_LBUTTONUP
            | WM_KEYDOWN
            | WM_CHAR
            | WM_RBUTTONDOWN
            | WM_RBUTTONUP
            | WM_HOTKEY
    ) && (session::hidden(hwnd) || unsafe { IsWindowVisible(hwnd) } == 0)
    {
        return 0;
    }
    let p = (lp as i16 as i32, (lp >> 16) as i16 as i32);
    if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_KEYDOWN)
        && CANVASES.with_borrow_mut(|all| {
            let Some(c) = all.get_mut(&hwnd) else { return false };
            c.editor.tray_click.is_some()
                && crate::tray::FollowUp::consume(
                    &mut c.editor.tray_click,
                    msg,
                    unsafe { GetMessageTime() as u32 },
                    (c.screen.x + p.0, c.screen.y + p.1),
                )
        })
    {
        return 0;
    }
    if monitor_choice::event(hwnd, msg, wp, lp) || live::event(hwnd, msg, wp, lp, p) {
        return 0;
    }
    if editor::palette::event(hwnd, msg, wp, p)
        || output_style::event(hwnd, msg, wp, p)
        || editor::chooser::event(hwnd, msg, wp, lp, p)
    {
        if matches!(msg, WM_KEYDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN) {
            resize::refresh_editor_cursor(hwnd);
        }
        return 0;
    }
    unsafe {
        if matches!(msg, WM_RBUTTONDOWN | WM_LBUTTONDOWN)
            && GetForegroundWindow() == hwnd
            && GetFocus() != hwnd
            && pin::interactive_id(hwnd).is_some()
        {
            SetFocus(hwnd);
        }
        if ocr::event(hwnd, msg, wp, lp, p) {
            return (msg == WM_SETCURSOR) as isize;
        }
        if long_view::event(hwnd, msg, wp, p) {
            return 0;
        }
        if msg == WM_MOUSEMOVE || msg == 0x02a3 {
            update(hwnd, |c| {
                let at = if msg == WM_MOUSEMOVE { p } else { (-1, -1) };
                if !c.editing
                    && c.anchor.is_none()
                    && let Some(s) = &mut c.smart
                {
                    s.hover(hwnd, at);
                }
                c.hover_button(hwnd, at)
            });
        }
        match msg {
            WM_SETCURSOR
                if wp == hwnd as usize
                    && (lp & 0xffff) as u32 == HTCLIENT
                    && long_view::cursor(hwnd) =>
            {
                return 1;
            }
            WM_SETCURSOR
                if wp == hwnd as usize
                    && (lp & 0xffff) as u32 == HTCLIENT
                    && resize::cursor(hwnd, false) =>
            {
                return 1;
            }
            WM_NCHITTEST
                if CANVASES.with_borrow(|all| {
                    all.get(&hwnd).is_some_and(|c| c.pass == pin::Mode::Through)
                }) =>
            {
                return HTTRANSPARENT as isize;
            }
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                reannotate::shape(hwnd);
                editor::watermark::sync(hwnd);
                let mut ps = PAINTSTRUCT::default();
                let display = BeginPaint(hwnd, &mut ps);
                let mut notice = None;
                update(hwnd, |c| {
                    c.paints += 1;
                    if c.editing && !c.pinned && !c.editor.busy() {
                        output_style::enforce_budget(c);
                    }
                    notice = c.paint_region(hwnd, display, ps.rcPaint);
                });
                EndPaint(hwnd, &ps);
                if let Some(message) = notice {
                    crate::tools::surface_notice(message);
                }
            }
            convert::READY => convert::finish(hwnd),
            WM_SETFOCUS => {
                convert::reactivate(hwnd);
                resize::refresh_editor_cursor(hwnd);
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            smart::READY | WM_TIMER
                if msg == smart::READY || matches!(wp, smart::DWELL | smart::TIMEOUT) =>
            {
                update(hwnd, |c| {
                    if let Some(s) = &mut c.smart {
                        s.event(hwnd, msg, wp);
                    }
                });
            }
            WM_TIMER if wp == zoom::BADGE_TIMER => zoom::expire(hwnd),
            WM_TIMER if wp == FEEDBACK => {
                KillTimer(hwnd, FEEDBACK);
                update(hwnd, |c| {
                    c.editor.status = None;
                    c.notices = Notices::default();
                });
                InvalidateRect(hwnd, null_mut(), 0);
            }
            export::READY => export::progress(hwnd, Some(wp)),
            WM_TIMER if wp == export::TIMER => export::progress(hwnd, None),
            WM_TIMER if wp == PIN_PRESS => {
                KillTimer(hwnd, PIN_PRESS);
                let mut cursor = POINT::default();
                if GetCapture() == hwnd
                    && GetCursorPos(&mut cursor) != 0
                    && ScreenToClient(hwnd, &mut cursor) != 0
                    && CANVASES.with_borrow(|all| {
                        all.get(&hwnd).is_some_and(|c| {
                            c.editor.pressed == Some(Action::Pin)
                                && c.editor
                                    .pin_press
                                    .is_some_and(|start| start.elapsed().as_millis() >= 450)
                                && c.button((cursor.x, cursor.y)) == Some(Action::Pin)
                        })
                    })
                {
                    interrupt(hwnd, WM_CANCELMODE);
                    editor::pin_menu(hwnd);
                }
            }
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK
                if CANVASES.with_borrow(|all| {
                    all.get(&hwnd).is_some_and(|c| {
                        c.editor.sampling.is_some()
                            && c.editor.pressed.is_none()
                            && c.control_cursor(p).is_none()
                    })
                }) =>
            {
                if msg == WM_MOUSEMOVE || session::foreground(hwnd) {
                    update(hwnd, |c| c.sample_point(hwnd, Some(p), msg != WM_MOUSEMOVE));
                }
            }
            WM_LBUTTONUP | WM_MOUSEWHEEL
                if CANVASES.with_borrow(|all| {
                    all.get(&hwnd)
                        .is_some_and(|c| c.editor.sampling.is_some() && c.editor.pressed.is_none())
                }) =>
            {
                // Sampling does not start a stroke, drag or text insertion.
            }
            WM_MOUSEWHEEL if wp & 0xffff == 0 && GetKeyState(VK_MENU.into()) >= 0 => {
                let delta = (wp >> 16) as i16;
                if placement::current(hwnd).is_some_and(|(_, pinned)| pinned) {
                    zoom::wheel(hwnd, p, delta);
                } else if WindowFromPoint(POINT { x: p.0, y: p.1 }) == hwnd {
                    update(hwnd, |c| {
                        if !c.editing
                            && c.anchor.is_none()
                            && let Some(s) = &mut c.smart
                        {
                            s.wheel(hwnd, p, delta);
                        } else {
                            c.step_width(hwnd, delta);
                        }
                    });
                }
            }
            WM_MOUSEWHEEL if wp & 0xffff == CTRL_HELD && GetKeyState(VK_MENU.into()) >= 0 => {
                pin::opacity_wheel(hwnd, p, (wp >> 16) as i16);
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK
                if pin::interactive_id(hwnd).is_some()
                    && ocr::review_hit(hwnd, p, msg == WM_LBUTTONDBLCLK) =>
            {
                return 0;
            }
            WM_LBUTTONDBLCLK if pin::interactive_id(hwnd).is_some() => {
                if CANVASES.with_borrow(|all| all.get(&hwnd).is_some_and(|c| c.button(p).is_none()))
                {
                    reannotate::close(hwnd);
                }
            }
            WM_LBUTTONDBLCLK
                if CANVASES.with_borrow(|all| {
                    all.get(&hwnd).is_some_and(|c| {
                        !c.pinned
                            && c.editing
                            && c.control_cursor(p).is_none()
                            && !c.editor.busy()
                            && !c.editor.composing
                    })
                }) =>
            {
                let mut text = false;
                update(hwnd, |c| {
                    let point = c.source_point(p);
                    text = c.editor.edit_text(point, c.selection)
                });
                if text {
                    InvalidateRect(hwnd, null_mut(), 0);
                } else if crate::settings::enabled(crate::settings::DOUBLE_COPY) {
                    execute(hwnd, Action::Copy);
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let Some(button) = CANVASES.with_borrow(|all| {
                    let c = all.get(&hwnd)?;
                    let button = c.button(p);
                    if button.is_none() && c.control_cursor(p).is_some() {
                        return None;
                    }
                    if !c.pass.interactive()
                        || c.editor.composing
                        || c.editor.busy()
                        || c.anchor.is_some()
                        || (!c.pinned && button.is_some_and(|a| c.editor.blocked_button(a)))
                        || button.is_some_and(|a| !allow_press(a, msg, session::foreground(hwnd)))
                        || (button.is_some_and(transfer) && session::waiting())
                    {
                        return None;
                    }
                    Some(button)
                }) else {
                    return 0;
                };
                if !button.is_some_and(transfer) {
                    session::changed(hwnd);
                }
                let mut drag = false;
                let mut adjusting = false;
                update(hwnd, |c| {
                    if c.pinned && button.is_none() {
                        drag = true
                    } else if let Some(action) = button {
                        if !c.pinned {
                            c.hover_button(hwnd, p);
                            c.invalidate_hover(hwnd, Some(action));
                        }
                        c.editor.pressed = Some(action);
                        if action == Action::OriginalImage {
                            c.editor.recognition.peek();
                            InvalidateRect(hwnd, null_mut(), 0);
                        }
                        if action == Action::Pin {
                            c.editor.pin_press = Some(std::time::Instant::now());
                            SetTimer(hwnd, PIN_PRESS, 450, None);
                        }
                        c.editor.copy_start = None;
                        if matches!(
                            action,
                            Action::Copy | Action::PinCopy | Action::CopyContrast
                        ) {
                            c.editor.copy_start = Some(CopyPress {
                                snapshot: (GetClipboardSequenceNumber(), GetClipboardOwner()),
                                private: wp & SHIFT_HELD != 0,
                            });
                        }
                    } else if c.editing {
                        let p = c.source_point(p);
                        let a = c.selection;
                        let selecting = c.editor.tool == Tool::Select;
                        let inside =
                            (a.x..a.x + a.w).contains(&p.0) && (a.y..a.y + a.h).contains(&p.1);
                        if selecting && inside && c.editor.select(p, a) {
                            adjusting = true;
                        } else if c.begin_adjust(
                            p,
                            wp & CTRL_HELD != 0 || (selecting && inside && !c.editor.marked()),
                        ) {
                            adjusting = c.editor.adjusting.is_some();
                        } else if inside {
                            if c.editor.tool == Tool::Text {
                                c.press_label(hwnd, p, wp & SHIFT_HELD != 0);
                                return;
                            } else if c.begin_stroke(hwnd, p) {
                                return;
                            }
                        } else if c.editor.whiteboard && selecting && c.adjustable() {
                            // A press outside the crop, away from its resize grips,
                            // starts another crop on the same blank bitmap.
                            c.replace_selection(Area::default());
                            c.anchor = Some(p);
                            c.selection = area(p, p, c.screen);
                        }
                        InvalidateRect(hwnd, null_mut(), 0);
                    } else {
                        if let Some(s) = &mut c.smart {
                            s.press(hwnd, p);
                        }
                        c.anchor = Some(p);
                        c.selection = area(p, p, c.screen);
                        if c.smart.is_none() {
                            c.invalidate_lens(hwnd, p, c.selection);
                        }
                    }
                });
                if drag {
                    placement::drag(hwnd, p);
                } else if adjusting && !session::foreground(hwnd) {
                    interrupt(hwnd, WM_CANCELMODE);
                } else if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE == 0 {
                    SetCapture(hwnd);
                    if adjusting && GetCapture() != hwnd {
                        interrupt(hwnd, WM_CANCELMODE);
                    }
                }
            }
            WM_MOUSEMOVE | WM_LBUTTONUP => {
                let mut redraw = false;
                let mut run = None;
                let mut copy_start = None;
                let mut pressed = false;
                update(hwnd, |c| {
                    let source_point = c.source_point(p);
                    pressed = c.editor.pressed.is_some() && !c.pinned;
                    if c.editor.pressed == Some(Action::Pin)
                        && (msg == WM_LBUTTONUP || c.button(p) != Some(Action::Pin))
                    {
                        KillTimer(hwnd, PIN_PRESS);
                        c.editor.pin_press = None;
                    }
                    let done = msg == WM_LBUTTONUP;
                    let before = if !done && c.editor.previewing_annotation() {
                        c.editor.annotation_damage(c.selection)
                    } else {
                        None
                    };
                    if c.editor.moving() {
                        if GetCapture() != hwnd || !session::foreground(hwnd) {
                            c.editor.cancel();
                            redraw = true;
                        } else if done {
                            c.finish_drag(hwnd, source_point);
                        } else {
                            redraw = c.editor.track(source_point, c.selection, false);
                        }
                    } else if c.editor.adjusting.is_some() {
                        let valid = GetCapture() == hwnd && session::foreground(hwnd);
                        let before = c.preview();
                        redraw = c.track_adjust(p, msg == WM_LBUTTONUP, valid);
                        if redraw && valid && msg == WM_MOUSEMOVE {
                            mask::moved(hwnd, before, c.preview());
                            if c.editor.whiteboard {
                                InvalidateRect(hwnd, &c.size_chip_bounds(before), 0);
                                InvalidateRect(hwnd, &c.size_chip_bounds(c.preview()), 0);
                            } else {
                                // Changing the size can shift all the shortcut text.
                                InvalidateRect(
                                    hwnd,
                                    &RECT {
                                        left: 0,
                                        top: 0,
                                        right: c.screen.w,
                                        bottom: 64,
                                    },
                                    0,
                                );
                            }
                            redraw = false;
                        }
                    } else if let Some(start) = c.anchor {
                        let before = c.preview();
                        let mut next = area(start, p, c.screen);
                        if let Some(s) = &mut c.smart {
                            if s.selecting(start, p, next) {
                                if !done {
                                    return;
                                }
                                next = s.current().unwrap_or_default();
                            }
                            s.stop(hwnd);
                        }
                        c.selection = next;
                        if msg == WM_LBUTTONUP {
                            redraw = true;
                            c.anchor = None;
                            c.editing = c.selection.w >= 8 && c.selection.h >= 8;
                            if c.editing {
                                run = c.editor.auto_action.take();
                                if run == Some(Action::Copy) {
                                    copy_start = Some(CopyPress {
                                        snapshot: (
                                            GetClipboardSequenceNumber(),
                                            GetClipboardOwner(),
                                        ),
                                        private: wp & SHIFT_HELD != 0,
                                    });
                                }
                            } else {
                                c.selection = Area::default();
                                if let Some(s) = &mut c.smart {
                                    s.reset(hwnd);
                                }
                            }
                        } else if before != c.selection {
                            mask::moved(hwnd, before, c.selection);
                            c.invalidate_lens(hwnd, start, before);
                            c.invalidate_lens(hwnd, start, c.selection);
                        }
                    } else if msg == WM_LBUTTONUP && c.editor.pressed.is_some() {
                        let action = c.editor.pressed.take();
                        run = action
                            .filter(|&a| c.button(p) == Some(a))
                            .map(|a| c.editor.activate_button(a));
                        if action == Some(Action::OriginalImage) {
                            if c.editor.recognition.cancel_peek() {
                                run = None;
                            }
                            redraw = true;
                        }
                        if !c.pinned {
                            c.invalidate_hover(hwnd, action);
                            c.hover_button(hwnd, p);
                        }
                        copy_start = c.editor.copy_start.take();
                    } else if !c.release_label(hwnd, source_point, done) {
                        redraw = c.extend_stroke(hwnd, source_point, done);
                    }
                    if redraw && !done && c.editor.previewing_annotation() {
                        c.invalidate_annotation(hwnd, before);
                        redraw = false;
                    }
                });
                if msg == WM_LBUTTONUP {
                    let captured = GetCapture() == hwnd;
                    if captured {
                        ReleaseCapture();
                    }
                    if run.is_some_and(|a| !allow_release(a, captured, session::foreground(hwnd))) {
                        return 0;
                    }
                }
                if let Some(action @ (Action::Copy | Action::PinCopy | Action::CopyContrast)) = run
                {
                    if let Some(press) = copy_start {
                        if press.private == (wp & SHIFT_HELD != 0) {
                            dispatch(hwnd, action, Some(press.snapshot), press.private);
                        } else {
                            update(hwnd, |c| c.editor.status = Some("Shift 状态已变，未复制"));
                            SetTimer(hwnd, FEEDBACK, 2200, None);
                            redraw = true;
                        }
                    }
                } else if let Some(action) = run {
                    execute(hwnd, action);
                }
                if msg == WM_LBUTTONUP || pressed {
                    resize::refresh_editor_cursor(hwnd);
                }
                if redraw {
                    InvalidateRect(hwnd, null_mut(), 0);
                }
            }
            WM_CAPTURECHANGED => interrupt(hwnd, msg),
            WM_CANCELMODE => {
                interrupt(hwnd, msg);
                // Let Windows cancel an in-progress native caption move too.
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            WM_IME_STARTCOMPOSITION | WM_IME_ENDCOMPOSITION | WM_KILLFOCUS | WM_INPUTLANGCHANGE => {
                session::changed(hwnd);
                interrupt(hwnd, msg);
                if msg != WM_KILLFOCUS {
                    resize::refresh_editor_cursor(hwnd);
                }
                if msg == WM_IME_STARTCOMPOSITION
                    && let Some(caret) = CANVASES.with_borrow(|all| {
                        all.get(&hwnd)
                            .and_then(|c| c.search_caret().or_else(|| c.text_caret()))
                    })
                {
                    ime::position(hwnd, caret);
                }
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            WM_KEYDOWN
                if CANVASES
                    .with_borrow(|all| all.get(&hwnd).is_some_and(|c| c.editor.composing)) =>
            {
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            WM_CLOSE
                if placement::current(hwnd).is_some_and(|(_, pin)| pin)
                    || reannotate::history(hwnd)
                    || reannotate::missing_target(hwnd) =>
            {
                reannotate::close(hwnd)
            }
            WM_KEYDOWN if wp == VK_ESCAPE as usize && first_press(lp) => {
                let mut handled = false;
                update(hwnd, |c| handled = c.editor.escape());
                if handled {
                    interrupt(hwnd, WM_CANCELMODE);
                    InvalidateRect(hwnd, null_mut(), 0);
                } else {
                    reannotate::close(hwnd);
                }
            }
            WM_KEYDOWN
                if !matches!(wp as u16, VK_F2 | VK_F3 | VK_F4 | VK_F5 | VK_F8)
                    && CANVASES.with_borrow(|all| {
                        all.get(&hwnd).is_some_and(|c| c.editor.sampling.is_some())
                    }) =>
            {
                probe::key(hwnd, wp as u16, first_press(lp));
            }
            WM_KEYDOWN if wp == VK_DELETE as usize && first_press(lp) => {
                execute(hwnd, Action::Delete)
            }
            WM_KEYDOWN
                if wp == VK_RETURN as usize
                    && CANVASES.with_borrow(|all| {
                        all.get(&hwnd)
                            .is_some_and(|c| !c.pinned && c.editor.tool == Tool::Watermark)
                    }) =>
            {
                update(hwnd, |c| c.editor.apply_watermark());
                InvalidateRect(hwnd, null_mut(), 0);
            }
            WM_KEYDOWN | WM_KEYUP if wp == VK_CONTROL as usize => {
                if msg == WM_KEYUP {
                    update(hwnd, |c| c.zoom.end_wheel());
                }
                resize::cursor(hwnd, true);
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            WM_KEYDOWN
                if matches!(wp as u16, VK_0 | VK_NUMPAD0)
                    && first_press(lp)
                    && GetKeyState(VK_CONTROL.into()) < 0
                    && GetKeyState(VK_SHIFT.into()) >= 0
                    && GetKeyState(VK_MENU.into()) >= 0 =>
            {
                long_view::reset(hwnd);
            }
            WM_KEYDOWN
                if matches!(wp as u16, VK_C | VK_I | VK_O | VK_S)
                    && GetKeyState(VK_CONTROL.into()) < 0
                    && GetKeyState(VK_MENU.into()) >= 0 =>
            {
                if first_press(lp) {
                    let shift = GetKeyState(VK_SHIFT.into()) < 0;
                    match wp as u16 {
                        VK_C => dispatch(hwnd, Action::Copy, None, shift),
                        VK_S if shift && reannotate::history(hwnd) => execute(hwnd, Action::SaveCopy),
                        VK_S => execute(hwnd, Action::Save),
                        VK_I if shift => execute(hwnd, Action::Collect),
                        VK_O if shift => execute(hwnd, Action::Recognize),
                        _ => {}
                    }
                }
            }
            WM_KEYDOWN
                if wp == VK_RETURN as usize
                    && first_press(lp)
                    && GetKeyState(VK_CONTROL.into()) >= 0 =>
            {
                if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE != 0 {
                    execute(hwnd, Action::Pin);
                } else if placement::current(hwnd).is_some_and(|(_, pinned)| !pinned)
                    && !reannotate::history(hwnd)
                {
                    execute(hwnd, Action::Copy);
                }
            }
            WM_KEYDOWN if wp == VK_F2 as usize => execute(hwnd, Action::Pick(Tool::Pen)),
            WM_KEYDOWN if wp == VK_F3 as usize => execute(hwnd, Action::Pick(Tool::Box)),
            WM_KEYDOWN if wp == VK_F4 as usize => execute(hwnd, Action::Pick(Tool::Arrow)),
            WM_KEYDOWN if wp == VK_F5 as usize => execute(hwnd, Action::Pick(Tool::Mask)),
            WM_KEYDOWN if wp == VK_F8 as usize && GetKeyState(VK_CONTROL.into()) >= 0 => {
                execute(hwnd, Action::Pick(Tool::Text))
            }
            WM_KEYDOWN
                if matches!(wp as u16, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN)
                    && pin::motion::nudge(hwnd, wp as u16) => {}
            WM_KEYDOWN
                if matches!(
                    wp as u16,
                    VK_F6 | VK_F7 | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN
                ) =>
            {
                if wp != VK_F7 as usize || first_press(lp) {
                    session::changed(hwnd);
                    update(hwnd, |c| {
                        let shift = GetKeyState(VK_SHIFT.into()) < 0;
                        if !c.nudge_item(hwnd, wp as u16, shift) {
                            if wp == VK_F6 as usize {
                                c.reselect(hwnd);
                            } else {
                                c.reframe(wp as u16, shift);
                            }
                            InvalidateRect(hwnd, null_mut(), 0);
                        }
                    });
                }
            }
            WM_CHAR
                if CANVASES.with_borrow(|all| {
                    all.get(&hwnd).is_some_and(|c| c.editor.sampling.is_some())
                }) => {}
            WM_CHAR if wp == 1 && GetKeyState(VK_CONTROL.into()) < 0 => {
                session::changed(hwnd);
                update(hwnd, |c| {
                    c.reframe(VK_A, false);
                    if c.editing
                        && let Some(s) = &mut c.smart
                    {
                        s.stop(hwnd);
                    }
                });
                InvalidateRect(hwnd, null_mut(), 0);
            }
            // Copy, transfer and save are handled at key down. A translated control can
            // arrive after the modifier, focus or composition state has changed.
            WM_CHAR if matches!(wp, 3 | 9 | 13 | 15 | 19 | 27) => {}
            WM_CHAR if matches!(wp, 25 | 26) && GetKeyState(VK_CONTROL.into()) < 0 => {
                execute(hwnd, if wp == 25 { Action::Redo } else { Action::Undo });
            }
            WM_CHAR if editor::watermark::type_content(hwnd, wp) => {}
            WM_CHAR => {
                update(hwnd, |c| {
                    if c.editing && !c.pinned {
                        session::changed(hwnd);
                        c.input_label(hwnd, wp);
                    }
                });
            }
            WM_RBUTTONDOWN => {
                let mut context = false;
                update(hwnd, |c| {
                    if !c.pinned && c.editing && !c.editor.busy() && !c.editor.composing {
                        if c.button(p) == Some(Action::Pin) && session::foreground(hwnd) {
                            c.editor.pin_context = true;
                            context = true;
                        } else if c.control_cursor(p).is_none() && c.editor.sampling.is_none() {
                            c.editor.pick(Tool::Select);
                            c.editor.select(c.source_point(p), c.selection);
                            c.editor.cancel();
                            InvalidateRect(hwnd, null_mut(), 0);
                        }
                    }
                });
                if context {
                    SetCapture(hwnd);
                } else if pin::begin(hwnd, p, pin::Gesture::Pass) {
                    session::changed(hwnd);
                    SetCapture(hwnd);
                    if GetCapture() != hwnd || !pin::focused(hwnd) {
                        interrupt(hwnd, WM_CANCELMODE);
                    }
                }
            }
            WM_RBUTTONUP => {
                if GetCapture() == hwnd
                    && CANVASES.with_borrow(|all| {
                        all.get(&hwnd).is_some_and(|c| {
                            c.editor.pin_context && c.button(p) == Some(Action::Pin)
                        })
                    })
                {
                    interrupt(hwnd, msg);
                    editor::pin_menu(hwnd);
                } else if pin::release_pass(hwnd, p) {
                    let id = pin::interactive_id(hwnd);
                    interrupt(hwnd, msg);
                    if let Some(id) = id {
                        pin::menu(hwnd, id, p);
                    }
                } else {
                    interrupt(hwnd, msg);
                }
            }
            WM_HOTKEY if pin::recovery::active(hwnd) => {
                if let Some(request) = pin::request(msg, wp, lp) {
                    session::changed(hwnd);
                    interrupt(hwnd, msg);
                    pin::change(hwnd, request);
                }
            }
            WM_GETDPISCALEDSIZE if lp != 0 => {
                let Some((a, true)) = placement::current(hwnd) else {
                    return DefWindowProcW(hwnd, msg, wp, lp);
                };
                // Keep the user's physical zoom across DPI transitions.
                (lp as *mut SIZE).write(SIZE { cx: a.w, cy: a.h });
                return 1;
            }
            WM_SETTINGCHANGE if wp == SPI_SETWORKAREA as usize => {
                pin::group::cancel_move();
                // A taskbar move changes the available work area without
                // changing the physical capture coordinates.
                if !reannotate::reflow::request(hwnd, None) {
                    return DefWindowProcW(hwnd, msg, wp, lp);
                }
            }
            WM_DPICHANGED | WM_DISPLAYCHANGE => {
                if msg == WM_DISPLAYCHANGE {
                    pin::group::cancel_move();
                } else if zoom::sizing(hwnd)
                    || pin::motion::active(hwnd)
                    || pin::group::leading(hwnd)
                {
                    // Explicit zoom and linked moves already chose physical bounds.
                    return 0;
                }
                session::changed(hwnd);
                if let Some((a, pinned)) = placement::current(hwnd) {
                    let suggested = if msg == WM_DPICHANGED {
                        (lp as *const RECT).as_ref().copied()
                    } else {
                        None
                    };
                    if !reannotate::reflow::request(hwnd, suggested)
                        && !ocr::reflow(hwnd, suggested)
                        && !long_view::arrange(hwnd, suggested, false)
                    {
                        placement::display_changed(hwnd, a, pinned, suggested);
                    }
                }
            }
            WM_EXITSIZEMOVE => {
                ocr::reflow(hwnd, None);
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            WM_WINDOWPOSCHANGING if lp != 0 => {
                let result = DefWindowProcW(hwnd, msg, wp, lp);
                if let Some((a, pinned)) = placement::current(hwnd) {
                    placement::constrain(hwnd, a, pinned, &mut *(lp as *mut WINDOWPOS));
                }
                return result;
            }
            WM_WINDOWPOSCHANGED if lp != 0 => {
                let position = &*(lp as *const WINDOWPOS);
                if position.flags & SWP_NOMOVE == 0 {
                    update(hwnd, |c| {
                        if c.pinned {
                            if (position.x, position.y) != (c.screen.x, c.screen.y) {
                                c.zoom.interrupt();
                            }
                            c.screen.x = position.x;
                            c.screen.y = position.y;
                        }
                    });
                }
                if position.flags & SWP_NOMOVE == 0 {
                    pin::group::moved(hwnd, (position.x, position.y));
                    pin::move_badge(hwnd);
                }
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            WM_SIZE => {
                pin::shape(hwnd);
                ocr::resize_text(hwnd);
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            WM_DESTROY => {
                live::remove(hwnd);
                ocr::detach(hwnd);
                session::detach(hwnd);
                export::detach(hwnd);
                convert::detach(hwnd);
                pin::recovery::release(hwnd, true);
                locate::detach(hwnd, true);
                reannotate::detach(hwnd);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        // A stationary mouse gets no WM_SETCURSOR on tool/width changes.
        // Capture also suppresses it while the highlighter paints its own tint.
        if matches!(
            msg,
            WM_MOUSEWHEEL
                | WM_KEYDOWN
                | WM_CHAR
                | WM_RBUTTONDOWN
                | WM_LBUTTONDOWN
                | WM_CAPTURECHANGED
        ) {
            resize::refresh_editor_cursor(hwnd);
        }
    }
    0
}
pub(super) fn has_suspended() -> bool {
    session::suspended().is_some()
}

/// Host-thread callback for the region recording worker's session notices.
pub(crate) fn region_record_event(token: usize, kind: usize) -> isize {
    record::event(token, kind)
}

pub(super) fn recognized(
    hwnd: HWND,
    token: usize,
    result: Result<(), &'static str>,
    may_suspend: bool,
) -> bool {
    session::complete(hwnd, token, result, may_suspend)
}

pub(super) fn restore_after_failed_reveal(hwnd: HWND) {
    session::restore_after_failed_reveal(hwnd);
}

pub fn open(owner: HWND, quiet: bool) {
    capture(owner, quiet, None, crate::home::CAPTURE);
}

pub(super) fn open_at(owner: HWND, point: Option<POINT>) {
    capture(owner, false, point, crate::home::CAPTURE);
}

pub(super) fn open_immediate(owner: HWND, point: POINT, guard: crate::tray::FollowUp) {
    let suspended = session::suspended();
    open_at(owner, Some(point));
    // The next queued mouse event may land on a fresh or a resumed editor.
    let active = unsafe { GetForegroundWindow() };
    CANVASES.with_borrow_mut(|all| {
        if let Some(c) = all.get_mut(&active)
            && (!c.pinned || suspended == Some(active))
        {
            c.editor.tray_click = Some(guard);
        }
    });
}

pub(super) fn region(owner: HWND, command: usize) {
    modes::run(owner, command, None, unsafe { GetForegroundWindow() });
}

fn capture(owner: HWND, quiet: bool, point: Option<POINT>, command: usize) {
    capture_with_selection(owner, quiet, point, command, None);
}

pub(super) fn translation_selection(owner: HWND, bounds: Option<[i32; 4]>) {
    let point = bounds.map(|[x, y, _, _]| POINT { x, y });
    capture_with_selection(
        owner,
        false,
        point,
        crate::home::REGION_IMAGE_TRANSLATE,
        bounds,
    );
}

// UIA and the captured display use physical desktop coordinates. Never clip
// a stale or cross-monitor range into a plausible-looking selection.
fn selection_crop(screen: Area, [left, top, right, bottom]: [i32; 4]) -> Option<Area> {
    let x = left.checked_sub(screen.x)?;
    let y = top.checked_sub(screen.y)?;
    let w = right.checked_sub(left)?;
    let h = bottom.checked_sub(top)?;
    (x >= 0
        && y >= 0
        && w >= 8
        && h >= 8
        && x.checked_add(w)? <= screen.w
        && y.checked_add(h)? <= screen.h)
        .then_some(Area { x, y, w, h })
}

fn prepare_region(editor: &mut Editor, command: usize, quiet: bool) {
    use crate::home::*;
    // A task preview does not authorize an OCR clipboard action or a
    // screenshot record. Keep the temporary pin private as well.
    editor.skip_history = quiet || command == REGION_TODO;
    editor.auto_action = match command {
        REGION_PIN => Some(Action::Pin),
        REGION_OCR => Some(Action::Ocr),
        REGION_TODO => Some(Action::Todo),
        REGION_TRANSLATE => Some(Action::Translate),
        REGION_IMAGE_TRANSLATE => Some(Action::ImageTranslate),
        REGION_TABLE => Some(Action::Table),
        REGION_QR => Some(Action::Qr),
        REGION_LONG => Some(Action::Long),
        REGION_COPY => Some(Action::Copy),
        REGION_FAST | REGION_SAVE_AS => {
            editor.fast_save = Some(command == REGION_FAST);
            Some(Action::Save)
        }
        _ => None,
    };
}

fn capture_with_selection(
    owner: HWND,
    quiet: bool,
    point: Option<POINT>,
    command: usize,
    bounds: Option<[i32; 4]>,
) {
    if !quiet && long::activate() {
        return;
    }
    if !quiet && session::resume() {
        return;
    }
    if let Some(existing) =
        CANVASES.with_borrow(|m| m.iter().find_map(|(&hwnd, c)| (!c.pinned).then_some(hwnd)))
    {
        if !quiet && !record::pending_window(existing) && !reannotate::reflow::recover(existing) {
            unsafe {
                SetForegroundWindow(existing);
            }
        }
        return;
    }
    let whiteboard = command == crate::home::FULL_SCREEN_DRAW;
    let screen = if quiet {
        secondary()
    } else {
        placement::monitor(point)
    };
    let Some(s) = screen else {
        if whiteboard {
            crate::tools::surface_notice("无法定位全屏画布所在的显示器");
        }
        return;
    };
    let a = Area {
        x: s.left,
        y: s.top,
        w: s.right - s.left,
        h: s.bottom - s.top,
    };
    // Only a newly opened interactive canvas can authorize the sound below.
    let shutter = shutter::prepare(quiet);
    let canvas = if whiteboard {
        // The whole physical display is the initial crop, including on a
        // monitor with a negative origin. Never grab the screen or pointer.
        Canvas::allocate_dib(a, BitmapSource::Fill(255)).map(|mut c| {
            c.editor.whiteboard = true;
            c.selection = Area { x: 0, y: 0, ..a };
            c.editing = true;
            c
        })
    } else {
        match Canvas::desktop(a, quiet) {
            Ok(canvas) => Some(canvas),
            Err(error) => return crate::tools::surface_notice(error),
        }
    };
    if let Some(mut c) = canvas {
        use crate::home::*;
        c.editor.skip_history_locked = !gallery::enabled();
        prepare_region(&mut c.editor, command, quiet);
        c.editor.show_picker = !quiet && !crate::STATE.with_borrow(|host| host.hide_picker);
        if !quiet && !whiteboard {
            c.editor.output = output_style::Style::preferred();
        }
        c.editor.delivery = drafts::Delivery::start(&c.editor);
        if command == REGION_IMAGE_TRANSLATE
            && let Some(crop) = bounds.and_then(|b| selection_crop(a, b))
        {
            // Preselection is only a suggestion. No synthetic release and
            // no upload until a real click on the image translation tool.
            c.selection = crop;
            c.editing = true;
        }
        let window = show(owner, quiet, c);
        if !quiet && !window.is_null() && unsafe { IsWindowVisible(window) } != 0 {
            if let Some(shutter) = shutter {
                shutter.play();
            }
        } else if whiteboard {
            if CANVASES.with_borrow(|all| all.get(&window).is_some_and(|c| c.editor.whiteboard)) {
                unsafe {
                    DestroyWindow(window);
                }
            }
            crate::tools::surface_notice("无法显示全屏画布，请检查显示器状态");
        } else if !quiet {
            crate::tools::surface_notice("无法完整显示截图遮罩，请重新截图");
        }
    } else if whiteboard {
        crate::tools::surface_notice("无法创建全屏画布，请检查分辨率和可用内存");
    } else {
        crate::tools::surface_notice("无法截取当前屏幕");
    }
}
pub(super) fn pin_image(
    owner: HWND,
    panel: HWND,
    width: i32,
    height: i32,
    pixels: &[u8],
    translate: bool,
) -> bool {
    pin_pixels(owner, panel, width, height, pixels, None, translate)
}

// File pins use the monitor under the pointer after the picker closes. The
// original pixels stay in one DIB; only the initial window is scaled to fit.
pub(super) fn pin_file(
    owner: HWND,
    point: POINT,
    w: i32,
    h: i32,
    pixels: &[u8],
    alpha: bool,
) -> bool {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as _,
        ..Default::default()
    };
    let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return false;
    }
    let source = Area { x: 0, y: 0, w, h };
    let Some(mut c) = Canvas::allocate_dib(source, BitmapSource::Pixels(pixels, alpha)) else {
        return false;
    };
    let work = info.rcWork;
    let width = ((work.right - work.left) * 55 + 50) / 100;
    let height = ((work.bottom - work.top) * 55 + 50) / 100;
    let factor = (width as f64 / w as f64)
        .min(height as f64 / h as f64)
        .min(1.);
    c.zoom.fit_image(
        source,
        RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        },
    );
    let w = ((w as f64 * factor).round() as i32).max(1);
    let h = ((h as f64 * factor).round() as i32).max(1);
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    let (mut dpi_x, mut dpi_y) = (96, 96);
    unsafe {
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
    }
    let dpi = dpi_y.max(96) as i32;
    let screen = Area {
        x: (point.x - w / 2).clamp(work.left, (work.right - w).max(work.left)),
        y: (point.y - 30 * dpi / 96).clamp(work.top, (work.bottom - h).max(work.top)),
        w,
        h,
    };
    c.screen = screen;
    c.selection = source;
    c.editing = true;
    c.pinned = true;
    let hwnd = show(owner, false, c);
    if hwnd.is_null() {
        return false;
    }
    pin::change(hwnd, pin::Request::Place(screen));
    pin::interactive_id(hwnd).is_some()
}

fn pin_pixels(
    owner: HWND,
    panel: HWND,
    width: i32,
    height: i32,
    pixels: &[u8],
    long: Option<(Area, bool, bool)>,
    translate: bool,
) -> bool {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as _,
        ..Default::default()
    };
    unsafe {
        let monitor = if let Some((a, _, _)) = long {
            MonitorFromPoint(
                POINT {
                    x: a.x + a.w / 2,
                    y: a.y + a.h / 2,
                },
                MONITOR_DEFAULTTONEAREST,
            )
        } else {
            MonitorFromWindow(panel, MONITOR_DEFAULTTONEAREST)
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return false;
        }
    }
    let source = Area {
        x: 0,
        y: 0,
        w: width,
        h: height,
    };
    let Some(mut canvas) = Canvas::allocate_dib(source, BitmapSource::Pixels(pixels, false)) else {
        return false;
    };
    canvas.selection = source;
    canvas.pinned = true;
    canvas.editing = true;
    canvas.editor.skip_history = translate;
    if let Some((anchor, horizontal, skip)) = long {
        canvas.editor.skip_history = skip;
        long_view::place(&mut canvas, anchor, info.rcWork, horizontal, panel);
    } else {
        canvas.screen = canvas.zoom.fit_image(source, info.rcWork);
    }
    let screen = canvas.screen;
    if unsafe { GetForegroundWindow() } != panel {
        return false;
    }
    let hwnd = show(owner, false, canvas);
    if hwnd.is_null() {
        return false;
    }
    pin::change(hwnd, pin::Request::Place(screen));
    if pin::interactive_id(hwnd).is_none() {
        return false;
    }
    if translate {
        ocr::run(hwnd, Action::Translate);
    }
    true
}

fn show(owner: HWND, quiet: bool, mut c: Canvas) -> HWND {
    let a = c.screen;

    unsafe {
        let instance = GetModuleHandleW(null_mut());
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpszClassName: CLASS,
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_CROSS),
            lpfnWndProc: Some(callback),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | if quiet { WS_EX_NOACTIVATE } else { 0 },
            CLASS,
            CLASS,
            WS_POPUP | WS_CLIPCHILDREN,
            a.x,
            a.y,
            a.w,
            a.h,
            owner,
            null_mut(),
            instance,
            null_mut(),
        );
        if hwnd.is_null() {
            return null_mut();
        }
        let activate = !quiet && !c.pinned;
        let opening_mask = activate && !c.editing && c.editor.reedit.is_none();
        // The mask reapplies the physical monitor bounds at show time.
        // Other surfaces, including shaped history editors, keep their own bounds.
        if !opening_mask && !placement::ready(hwnd, a) {
            DestroyWindow(hwnd);
            return null_mut();
        }
        c.editor.strip_dpi =
            windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd).clamp(96, 480) as i32;
        if !c.pinned || c.editor.pin.long.is_some() {
            c.editor.toolbar_theme = platform_win::appearance::ToolbarTheme::load();
        }
        if !c.pinned {
            c.editor.simple_toolbar = !quiet
                && crate::settings::simple_toolbar(
                    !c.editor.whiteboard
                        && c.editor.reedit.is_none()
                        && c.editor.auto_action.is_none(),
                );
            if c.editor.simple_toolbar {
                c.editor.pinned_tools = crate::settings::pinned_tools::Slots::load();
            }
        }
        if opening_mask {
            let mut regions = smart::Regions::new(hwnd, a, c.editor.strip_dpi);
            regions.monitors = monitor_choice::Choice::load(&c);
            c.smart = Some(regions);
        }
        CANVASES.with_borrow_mut(|m| m.insert(hwnd, c));
        if !reannotate::shape(hwnd) {
            DestroyWindow(hwnd);
            return null_mut();
        }
        if opening_mask {
            if !mask::reveal(hwnd, a) {
                DestroyWindow(hwnd);
                return null_mut();
            }
        } else {
            ShowWindow(hwnd, if activate { SW_SHOW } else { SW_SHOWNOACTIVATE });
        }
        if activate {
            SetForegroundWindow(hwnd);
        }
        UpdateWindow(hwnd);
        hwnd
    }
}
fn exercise(index: usize, keep: bool) -> (HWND, u128, u128) {
    let start = std::time::Instant::now();
    open(null_mut(), true);
    unsafe {
        let h = CANVASES.with_borrow(|m| {
            m.iter()
                .find(|(_, c)| !c.pinned)
                .map(|(&h, _)| h)
                .unwrap_or(null_mut())
        });
        let mut pid = 0;
        if h.is_null() || GetWindowThreadProcessId(h, &mut pid) == 0 || pid != std::process::id() {
            std::process::exit(6)
        }
        let elapsed = start.elapsed();
        let screen = secondary().unwrap();
        for (msg, w, l) in [
            (WM_LBUTTONDOWN, 0, 0x00640064),
            (WM_LBUTTONUP, 0, 0x015e0258),
            (WM_LBUTTONDOWN, 0, 0x00c800c8),
            (WM_LBUTTONUP, 0, 0x00c801f4),
            (WM_CHAR, '中' as usize, 0),
        ] {
            SendMessageW(h, msg, w, l);
        }
        if keep {
            SendMessageW(h, WM_CHAR, (48 + index) as _, 0);
        }
        let typed = CANVASES.with_borrow(|m| m[&h].caption.first() == Some(&('中' as u16)));
        let pin_start = std::time::Instant::now();
        SendMessageW(h, WM_KEYDOWN, VK_RETURN as _, 0);
        UpdateWindow(h);
        let pin_time = pin_start.elapsed().as_micros();
        let mut r = RECT::default();
        GetWindowRect(h, &mut r);
        let mut ok = false;
        update(h, |c| {
            ok = c.pinned
                && r.left == screen.left + 100
                && r.top == screen.top + 100
                && r.right - r.left == 500
                && r.bottom - r.top == 250
                && typed
                && c.caption.is_empty()
                && GetPixel(c.dc, 200, 100) == 0x1644cd;
        });
        if !keep {
            DestroyWindow(h);
        }
        if !ok || CANVASES.with_borrow(|m| m.contains_key(&h) != keep) {
            std::process::exit(7)
        }
        (h, elapsed.as_micros(), pin_time)
    }
}
pub fn smoke(index: usize) {
    use windows_sys::Win32::System::Threading::*;
    let (_, elapsed, pin) = exercise(index, false);
    unsafe {
        println!(
            "{index},{elapsed},{pin},{},{}",
            GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS),
            GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS)
        );
    }
}

#[test]
fn todo_region_is_private_and_distinct_from_regular_ocr() {
    use crate::home::*;
    for (command, quiet, action, private) in [
        (REGION_TODO, false, Some(Action::Todo), true),
        (REGION_OCR, false, Some(Action::Ocr), false),
        (REGION_TRANSLATE, false, Some(Action::Translate), false),
        (CAPTURE, false, None, false),
        (CAPTURE, true, None, true),
    ] {
        let mut editor = Editor::default();
        prepare_region(&mut editor, command, quiet);
        assert!(editor.auto_action == action);
        assert_eq!(editor.skip_history, private);
        assert!(editor.fast_save.is_none());
    }
}

#[test]
fn intent_guard_capture_commands() {
    let mut editor = Editor::default();
    for action in [
        Action::Copy,
        Action::Save,
        Action::Collect,
        Action::Recognize,
        Action::Todo,
        Action::Privacy,
        Action::ReviewCopy,
        Action::ImageTranslate,
        Action::Pin,
        Action::PinCopy,
    ] {
        assert!(allow_press(action, WM_LBUTTONDOWN, true));
        assert!(!allow_press(action, WM_LBUTTONDOWN, false));
        assert!(!allow_press(action, WM_LBUTTONDBLCLK, true));
        assert!(allow_release(action, true, true));
        assert!(!allow_release(action, false, true));
        assert!(!allow_release(action, true, false));
        for msg in [
            WM_KILLFOCUS,
            WM_IME_STARTCOMPOSITION,
            WM_IME_ENDCOMPOSITION,
            WM_INPUTLANGCHANGE,
            WM_CANCELMODE,
            WM_CAPTURECHANGED,
            WM_RBUTTONUP,
            WM_HOTKEY,
        ] {
            editor.pressed = Some(action);
            editor.copy_start =
                matches!(action, Action::Copy | Action::PinCopy).then_some(CopyPress {
                    snapshot: (if action == Action::Copy { 0 } else { 41 }, null_mut()),
                    private: true,
                });
            cancel_intent(&mut editor, msg);
            assert!(!editor.busy() && editor.copy_start.is_none());
            assert_eq!(editor.composing, msg == WM_IME_STARTCOMPOSITION);
        }
    }
    // Editing probes deliberately use non-activating windows without capture.
    for action in [Action::Pick(Tool::Mask), Action::Undo, Action::Redo] {
        assert!(allow_press(action, WM_LBUTTONDBLCLK, false));
        assert!(allow_release(action, false, false));
    }
    assert!(first_press(1));
    assert!(!first_press((1 << 30) | 1));
}

#[test]
fn reverse_drag() {
    let bounds = Area {
        x: -1200,
        y: -50,
        w: 1200,
        h: 800,
    };
    assert_eq!(
        area((800, 850), (-10, 50), bounds),
        Area {
            x: 0,
            y: 50,
            w: 800,
            h: 750
        }
    );
}

fn private_bytes() -> usize {
    use windows_sys::Win32::System::{ProcessStatus::*, Threading::GetCurrentProcess};
    let mut info = PROCESS_MEMORY_COUNTERS_EX::default();
    unsafe {
        assert_ne!(
            K32GetProcessMemoryInfo(
                GetCurrentProcess(),
                (&mut info as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                size_of_val(&info) as _
            ),
            0
        );
    }
    info.PrivateUsage
}

fn pump(ms: u32) {
    let start = std::time::Instant::now();
    let duration = std::time::Duration::from_millis(ms as u64);
    unsafe {
        let mut msg = MSG::default();
        while start.elapsed() < duration {
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let left = duration.saturating_sub(start.elapsed());
            MsgWaitForMultipleObjects(
                0,
                std::ptr::null(),
                0,
                left.as_millis() as u32 + 1,
                QS_ALLINPUT,
            );
        }
    }
}

pub fn pin_lab() {
    let screen = secondary().expect("secondary required");
    assert!(
        screen.right - screen.left >= 1000 && screen.bottom - screen.top >= 1250,
        "secondary too small for ten non-overlapping pins"
    );
    let initial = private_bytes();
    let mut pins = vec![];
    for i in 0..10 {
        let (hwnd, _, _) = exercise(i, true);
        let x = screen.left + ((screen.right - screen.left - 500) * (i as i32 % 2)).max(0);
        let y = screen.top + (screen.bottom - screen.top - 250) * (i as i32 / 2) / 4;
        unsafe {
            assert_ne!(
                SetWindowPos(hwnd, HWND_TOPMOST, x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE),
                0
            );
        }
        pins.push(hwnd);
    }
    let counters = || {
        CANVASES.with_borrow(|all| {
            assert_eq!(all.len(), 10);
            assert!(
                all.values()
                    .all(|v| v.pinned && v.screen.w == 500 && v.screen.h == 250)
            );
            // Compare the flattened index glyphs instead of retaining their text.
            let labels: std::collections::HashSet<_> = all
                .values()
                .map(|v| {
                    (6..28)
                        .flat_map(|y| (24..35).map(move |x| unsafe { GetPixel(v.dc, x, y) }))
                        .collect::<Vec<_>>()
                })
                .collect();
            assert_eq!(labels.len(), 10);
            all.values().map(|v| v.paints).sum::<u64>()
        })
    };
    pump(300);
    let before = counters();
    let live = private_bytes();
    pump(5000);
    let after = counters();
    hit_test(pins[0]);
    for hwnd in pins {
        unsafe {
            DestroyWindow(hwnd);
        }
    }
    assert!(CANVASES.with_borrow(|m| m.is_empty()));
    println!(
        "count=10 crop_bytes={} private_before={initial} private_live={live} private_after={} static_5s_paints={}",
        500 * 250 * 4 * 10,
        private_bytes(),
        after - before
    );
}

// No mouse movement, synthetic system input, or interaction with a foreign HWND.
fn hit_test(pin: HWND) {
    unsafe {
        let mut r = RECT::default();
        assert_ne!(GetWindowRect(pin, &mut r), 0);
        let point = POINT {
            x: r.left + 50,
            y: r.top + 50,
        };
        let under = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            w!("BUTTON"),
            w!("受控命中目标"),
            WS_POPUP,
            r.left,
            r.top,
            200,
            100,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null_mut()),
            null_mut(),
        );
        assert!(!under.is_null());
        assert_ne!(
            SetWindowPos(
                under,
                pin,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW
            ),
            0
        );
        pump(50);
        assert_eq!(WindowFromPoint(point), pin);
        // This lab window is intentionally non-activating. Exercise the
        // transition and real hit testing without imitating a user gesture.
        pin::change(pin, pin::Request::Enable);
        pump(50);
        let hit = WindowFromPoint(point);
        let through = hit == under;
        println!(
            "hotkey_and_pass={} hit_pin={}",
            CANVASES.with_borrow(|m| m.get(&pin).is_some_and(|c| c.pass == pin::Mode::Through)),
            hit == pin
        );
        if CANVASES.with_borrow(|m| m.get(&pin).is_some_and(|c| c.pass == pin::Mode::Through)) {
            SendMessageW(pin, WM_HOTKEY, pin::RECOVER, pin::RECOVER_KEYS);
        }
        pump(50);
        let restored = WindowFromPoint(point) == pin;
        DestroyWindow(under);
        println!("hit_through={through} hit_restored={restored}");
        assert!(
            through && restored,
            "check pass-through style and recovery key availability"
        );
    }
}

pub fn recovery() {
    for i in 0..5 {
        exercise(i, false);
    }
    pump(1000);
    let before = private_bytes();
    println!("warmup=5 before_bytes={before}");
    println!("iteration,capture_to_update_us,pin_to_update_us,gdi_objects,user_objects");
    for i in 0..100 {
        smoke(i);
    }
    let at = std::time::Instant::now();
    for delay in [0, 30, 300, 600] {
        let duration = std::time::Duration::from_secs(delay);
        while at.elapsed() < duration {
            pump(duration.saturating_sub(at.elapsed()).as_millis() as u32 + 1);
        }
        let bytes = private_bytes();
        println!(
            "idle_ms={} private_bytes={} delta_bytes={}",
            at.elapsed().as_millis(),
            bytes,
            bytes as i64 - before as i64
        );
        if delay == 600 && bytes > before + 20 * 1024 * 1024 {
            std::process::exit(8)
        }
    }
}

#[test]
fn image_translation_preselects_physical_range_or_requires_manual_crop() {
    let screen = Area {
        x: -1920,
        y: -200,
        w: 1920,
        h: 1080,
    };
    assert_eq!(
        selection_crop(screen, [-1850, -100, -1600, -79]),
        Some(Area {
            x: 70,
            y: 100,
            w: 250,
            h: 21,
        })
    );
    for bounds in [
        [-32, 12, 20, 40],
        [-1921, -100, -1870, -80],
        [-1890, 100, -1883, 130],
        [-1890, 870, -1870, 900],
        [i32::MIN, -10, i32::MAX, 100],
        [-1900, -110, -1910, 500],
    ] {
        assert!(selection_crop(screen, bounds).is_none());
    }
}

pub(crate) fn copy_table_cells(
    dialog: HWND,
    value: &str,
    prior: (u32, HWND),
    private: bool,
) -> Result<(), &'static str> {
    dib::Packed::text_if_current(dialog, value, prior, private, || unsafe {
        GetForegroundWindow() == dialog
            && IsWindowVisible(dialog) != 0
            && IsWindowEnabled(dialog) != 0
    })
}
