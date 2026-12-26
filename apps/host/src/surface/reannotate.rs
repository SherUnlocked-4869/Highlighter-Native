//! Editing a pin is a transaction on its existing HWND. The original stays
//! hidden and owns its pixels until the replacement is ready. Esc, editor
//! teardown, and failed commits never overwrite the original.
use super::*;
use std::cell::Cell;
pub(super) mod reflow;

const MAX_BASE: usize = 16 * 1024 * 1024;
const TOTAL_BASE: usize = 32 * 1024 * 1024;
thread_local! { static BASE_BYTES:Cell<usize>=const {Cell::new(0)}; }

pub(super) struct Document {
    base: Option<Box<Canvas>>,
    content: Area,
    style: output_style::Style,
    bytes: usize,
}
impl Drop for Document {
    fn drop(&mut self) {
        let _ = BASE_BYTES.try_with(|n| n.set(n.get().saturating_sub(self.bytes)));
    }
}

// The visible pin is always flattened. Retain only the crop, never the
// original screen or undo list. A mask or mosaic forbids retaining the
// underlying pixels, even if a user later reopens the annotation editor.
pub(super) fn retain(source: &Canvas, pin: &mut Canvas) {
    let a = source.selection;
    let style = source.editor.output;
    // An explicit one-shot skip also excludes the in-memory editing base.
    // Keep only card geometry when a styled pin needs to be reopened.
    let keep_base = !source.editor.skip_history;
    let vectors = keep_base && source.editor.can_restore_objects();
    if !style.enabled && (!vectors || !source.editor.marked()) {
        return;
    }
    let plan = style.plan(a);
    let bytes = a.w as usize * a.h as usize * 4;
    let base = (keep_base && bytes <= MAX_BASE && BASE_BYTES.get() + bytes <= TOTAL_BASE)
        .then(|| {
            let mut base = Canvas::allocate(a, Some(source.dc))?;
            if vectors {
                base.editor.restore_objects(&source.editor, a);
            } else if !source.editor.paint_from(base.dc, source.dc, a, true)
                || unsafe { GdiFlush() } == 0
            {
                return None;
            }
            // The captured pointer belongs to the old image. Never query a new
            // cursor when the user later opens the editor on this pin.
            source.stamp_pointer(base.dc);
            base.selection = Area { x: 0, y: 0, ..a };
            Some(Box::new(base))
        })
        .flatten();
    // Over budget, keep just the content rectangle. Reopening a flat image
    // still strips the old card instead of wrapping it in a second one.
    let bytes = if base.is_some() { bytes } else { 0 };
    BASE_BYTES.set(BASE_BYTES.get() + bytes);
    pin.editor.document = Some(Document {
        base,
        content: plan.content,
        style,
        bytes,
    });
}

#[derive(Clone, Copy)]
struct Target {
    hwnd: HWND,
    id: u64,
}
impl Target {
    fn current(self) -> bool {
        pin::interactive_id(self.hwnd) == Some(self.id)
    }
    fn reveal(self) {
        if self.current() {
            unsafe {
                ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                SetForegroundWindow(self.hwnd);
                InvalidateRect(self.hwnd, null_mut(), 0);
            }
        }
    }
}

pub(super) struct Session {
    // History has no pin to restore. Its canvas owns the immutable base.
    target: Option<Target>,
    document: Option<gallery::Edit>,
    is_copy: bool,
    clean: u64,
    saving: Option<(u64, bool)>,
    prompting: bool,
    layout: reflow::State,
    view: Area,
    pub(super) header: Option<Area>,
    region: Option<[Option<Area>; 8]>,
}

pub(super) fn epoch(c: &Canvas) -> u64 {
    c.editor.reedit.as_ref().map_or(0, |s| s.layout.epoch)
}

pub(super) fn missing_target(hwnd: HWND) -> bool {
    CANVASES
        .with_borrow(|all| all.get(&hwnd)?.editor.reedit.as_ref()?.target)
        .is_some_and(|target| !target.current())
}

fn scaled(value: i32, num: i32, den: i32) -> i32 {
    (i64::from(value) * i64::from(num)).div_euclid(i64::from(den.max(1))) as i32
}

impl Canvas {
    pub(super) fn image_view(&self) -> Area {
        self.editor
            .reedit
            .as_ref()
            .map_or(self.selection, |s| s.view)
    }
    pub(super) fn source_point(&self, (x, y): Pt) -> Pt {
        let Some(s) = &self.editor.reedit else {
            return (x, y);
        };
        let view = s.view;
        (
            scaled(x - view.x, self.selection.w, view.w),
            scaled(y - view.y, self.selection.h, view.h),
        )
    }
    pub(super) fn view_point(&self, r: RECT) -> RECT {
        let Some(s) = &self.editor.reedit else {
            return r;
        };
        let view = s.view;
        let x = |n| view.x + scaled(n, view.w, self.selection.w);
        let y = |n| view.y + scaled(n, view.h, self.selection.h);
        RECT {
            left: x(r.left),
            top: y(r.top),
            right: x(r.right),
            bottom: y(r.bottom),
        }
    }
}

impl Session {
    pub(super) fn edits_pin(&self) -> bool {
        self.target.is_some()
    }

    pub(super) fn paint(&self, c: &Canvas, dc: HDC) -> bool {
        let view = self.view;
        let src = c.selection;
        unsafe {
            if let Some(a) = self.header {
                let mut r = RECT {
                    left: a.x,
                    top: a.y,
                    right: a.x + a.w,
                    bottom: a.y + a.h,
                };
                let saved = SaveDC(dc);
                if saved != 0 {
                    SetDCBrushColor(dc, 0x302118);
                    FillRect(dc, &r, GetStockObject(DC_BRUSH));
                    SetBkMode(dc, TRANSPARENT as i32);
                    SetTextColor(dc, 0xffffff);
                    dib::select_caption_font(dc);
                    let label = if self.is_copy {
                        pick("编辑副本", "Editing copy", "編輯副本")
                    } else {
                        pick("历史截图", "History", "歷史截圖")
                    };
                    let shortcuts = pick(
                        "Ctrl+S 保存修订    Ctrl+Shift+S 存为副本    Esc 退出",
                        "Ctrl+S Save revision    Ctrl+Shift+S Save copy    Esc Exit",
                        "Ctrl+S 儲存修訂    Ctrl+Shift+S 存為副本    Esc 結束",
                    );
                    let mut title = wide(&format!("{label}    {shortcuts}"));
                    DrawTextW(
                        dc,
                        title.as_mut_ptr(),
                        -1,
                        &mut r,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                    RestoreDC(dc, saved);
                }
            }
            let image = RECT {
                left: view.x,
                top: view.y,
                right: view.x + view.w,
                bottom: view.y + view.h,
            };
            if RectVisible(dc, &image) == 0 {
                return true;
            }
            let saved = SaveDC(dc);
            if saved == 0 {
                return false;
            }
            // Only the display is scaled. Hit tests and all edits stay in
            // native source pixels, including after changing monitor DPI.
            let ok = SetStretchBltMode(dc, COLORONCOLOR) != 0
                && StretchBlt(
                    dc, view.x, view.y, view.w, view.h, c.dc, 0, 0, src.w, src.h, SRCCOPY,
                ) != 0
                && SetMapMode(dc, MM_ANISOTROPIC as i32) != 0
                && SetWindowExtEx(dc, src.w, src.h, null_mut()) != 0
                && SetViewportExtEx(dc, view.w, view.h, null_mut()) != 0
                && OffsetViewportOrgEx(dc, view.x, view.y, null_mut()) != 0
                && c.editor.paint_from(dc, c.dc, src, false);
            RestoreDC(dc, saved) != 0 && ok
        }
    }
}

fn make_editor(pin: &Canvas, target: Target, work: RECT) -> Option<Canvas> {
    let doc = pin.editor.document.as_ref();
    let content = doc.map_or(pin.selection, |d| d.content);
    let base = doc.and_then(|d| d.base.as_deref());
    let (crop, source) = base.map_or((content, pin.dc), |c| (c.selection, c.dc));
    let mut edit = Canvas::allocate(crop, Some(source))?;
    if let Some(c) = base {
        edit.editor.restore_objects(&c.editor, c.selection);
    }
    if let Some(d) = doc {
        edit.editor.output = d.style;
    }
    edit.editor.skip_history = pin.editor.skip_history;
    edit.selection = Area { x: 0, y: 0, ..crop };
    let mut display = pin.pin_view();
    display.x += pin.screen.x;
    display.y += pin.screen.y;
    let sx = |n| scaled(n, display.w, pin.selection.w);
    let sy = |n| scaled(n, display.h, pin.selection.h);
    layout(
        edit,
        Some(target),
        work,
        Area {
            x: display.x + sx(content.x),
            y: display.y + sy(content.y),
            w: sx(content.w).max(1),
            h: sy(content.h).max(1),
        },
    )
}

fn layout(mut edit: Canvas, target: Option<Target>, work: RECT, display: Area) -> Option<Canvas> {
    edit.editor.skip_history_locked = !gallery::enabled();
    edit.editor.show_picker = !crate::STATE.with_borrow(|state| state.hide_picker);
    edit.editing = true;
    let (screen, view, header) = geometry(work, display, target.is_some(), edit.editor.strip_dpi)?;
    edit.screen = screen;
    edit.editor.reedit = Some(Session {
        target,
        document: None,
        is_copy: false,
        clean: edit.editor.content_key(),
        saving: None,
        prompting: false,
        layout: reflow::State::new(display),
        view,
        header,
        region: None,
    });
    Some(edit)
}

fn geometry(work: RECT, display: Area, pin: bool, dpi: i32) -> Option<(Area, Area, Option<Area>)> {
    let (ww, wh) = (
        work.right.checked_sub(work.left)?,
        work.bottom.checked_sub(work.top)?,
    );
    let (width, height) = (display.w, display.h);
    let dip = |n: i32| n * dpi.clamp(96, 480) / 96;
    let header_h = dip(30);
    let margin = if pin { dip(56) } else { dip(118) };
    if width <= 0 || height <= 0 || ww < 320 || wh < 100 || wh <= margin {
        return None;
    }
    let scale = (ww as f64 / width as f64)
        .min((wh - margin) as f64 / height as f64)
        .min(1.);
    let w = ((width as f64 * scale).round() as i32).max(1);
    let h = ((height as f64 * scale).round() as i32).max(1);
    let (x, y) = if pin {
        (
            display.x.clamp(work.left, work.right - w),
            display.y.clamp(work.top, work.bottom - h),
        )
    } else {
        (
            work.left + (ww - w) / 2,
            work.top + (wh - h - margin) / 2 + header_h,
        )
    };
    let screen_w = w.max(dip(1040)).min(ww);
    let screen_h = (h + margin).max(500).min(wh);
    let top = if !pin {
        y - header_h
    } else if y + h > work.bottom - margin {
        y.saturating_sub(margin).max(work.top)
    } else {
        y
    };
    let screen = Area {
        x: x.saturating_sub((screen_w - w) / 2)
            .clamp(work.left, work.right - screen_w),
        y: top.clamp(work.top, work.bottom - screen_h),
        w: screen_w,
        h: screen_h,
    };
    let view = Area {
        x: x - screen.x,
        y: (y - screen.y).min(screen_h - h),
        w,
        h,
    };
    let header = (!pin).then(|| {
        let width = w.max(dip(410)).min(screen_w);
        Area {
            x: (screen_w - width) / 2,
            y: view.y - header_h,
            w: width,
            h: header_h,
        }
    });
    Some((screen, view, header))
}

pub(crate) fn open_history(
    host: HWND,
    panel: HWND,
    pid: u32,
    w: i32,
    h: i32,
    pixels: &[u8],
    document: gallery::Edit,
    layers: &[u8],
) -> bool {
    let authorized = || unsafe {
        let mut current = 0;
        GetForegroundWindow() == panel
            && GetWindowThreadProcessId(panel, &mut current) != 0
            && current == pid
            && crate::home::owns(pid)
            && IsWindowVisible(panel) != 0
            && IsIconic(panel) == 0
            && !CANVASES.with_borrow(|all| all.values().any(|c| !c.pinned))
    };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as _,
        ..Default::default()
    };
    if !authorized()
        || unsafe {
            GetMonitorInfoW(
                MonitorFromWindow(panel, MONITOR_DEFAULTTONEAREST),
                &mut info,
            )
        } == 0
    {
        return false;
    }
    let source = Area { x: 0, y: 0, w, h };
    let Some(mut edit) = Canvas::allocate_dib(source, BitmapSource::Pixels(pixels, false)) else {
        return false;
    };
    edit.selection = source;
    if !layers.is_empty() && !edit.editor.restore_layers(layers, source, document.output) {
        return false;
    }
    edit.editor.strip_dpi =
        unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForWindow(panel) }.clamp(96, 480) as i32;
    let Some(mut edit) = layout(edit, None, info.rcWork, source) else {
        return false;
    };
    if let Some(session) = &mut edit.editor.reedit {
        session.document = Some(document);
    }
    authorized() && !show(host, false, edit).is_null()
}

pub(super) fn revision(hwnd: HWND) -> Result<Option<gallery::Revision>, &'static str> {
    CANVASES.with_borrow(|all| {
        let Some(c) = all.get(&hwnd) else {
            return Ok(None);
        };
        let Some(document) = c.editor.reedit.as_ref().and_then(|s| s.document.as_ref()) else {
            return Ok(None);
        };
        Ok(Some(document.request(layers(c, document)?)))
    })
}

fn layers(c: &Canvas, document: &gallery::Edit) -> Result<Option<Vec<u8>>, &'static str> {
    if document.flat_only {
        Ok(None)
    } else {
        c.editor.history_layers(c.selection)
    }
}

pub(super) fn pending(c: &Canvas, current: u64) -> (bool, bool) {
    let Some(session) = c.editor.reedit.as_ref() else {
        return (false, false);
    };
    let saving = session.prompting || session.saving.is_some();
    let dirty = saving || c.editor.busy() || c.editor.composing || session.clean != current;
    (dirty, saving)
}

pub(super) fn history(hwnd: HWND) -> bool {
    CANVASES.with_borrow(|all| {
        all.get(&hwnd)
            .and_then(|c| c.editor.reedit.as_ref())
            .is_some_and(|s| s.target.is_none())
    })
}

pub(super) fn close(hwnd: HWND) {
    // The proofreader is owned by this canvas. Destroying the pin would
    // terminate the editor without giving its draft a chance to close.
    if ocr::protect_proof(hwnd) {
        return;
    }
    enum Choice {
        Close,
        Ask(HBITMAP, bool, u64, u64),
        Keep,
    }
    let orphaned = missing_target(hwnd);
    let choice = CANVASES.with_borrow_mut(|all| {
        let Some(c) = all.get_mut(&hwnd) else {
            return Choice::Keep;
        };
        if !orphaned
            && !c
                .editor
                .reedit
                .as_ref()
                .is_some_and(|s| s.document.is_some())
        {
            return Choice::Close;
        }
        if c.editor.busy() || c.editor.composing {
            return Choice::Keep;
        }
        let key = c.editor.content_key();
        let Some(session) = &mut c.editor.reedit else {
            return Choice::Keep;
        };
        if session.prompting || session.saving.is_some() {
            return Choice::Keep;
        }
        if session.clean == key {
            return Choice::Close;
        }
        session.prompting = true;
        Choice::Ask(
            c.bmp,
            !orphaned && !c.editor.skip_history && gallery::enabled(),
            key,
            session.layout.epoch,
        )
    });
    match choice {
        Choice::Keep => return,
        Choice::Close => {}
        Choice::Ask(bitmap, writable, key, epoch) => {
            let (text, flags) = if writable {
                (
                    "保存修改后退出截图编辑？选择“否”将放弃修改，选择“取消”继续编辑。",
                    MB_YESNOCANCEL | MB_DEFBUTTON3,
                )
            } else if orphaned {
                (
                    pick(
                        "原贴图已关闭。放弃修改并退出吗？选择“否”返回编辑，可按 Ctrl+S 另存 PNG。",
                        "The original pin closed. Discard changes? Choose No to return and press Ctrl+S to save a PNG.",
                        "原貼圖已關閉。要放棄修改並退出嗎？選擇「否」返回編輯，可按 Ctrl+S 另存 PNG。",
                    ),
                    MB_YESNO | MB_DEFBUTTON2,
                )
            } else {
                (
                    "本次不记录历史，退出会丢失修改。仍要退出吗？",
                    MB_YESNO | MB_DEFBUTTON2,
                )
            };
            // MessageBox runs a nested message loop. Recheck the canvas
            // and its content before applying the answer.
            let answer = unsafe {
                MessageBoxW(
                    hwnd,
                    wide(tr(text)).as_ptr(),
                    wide(tr("截图历史")).as_ptr(),
                    flags | MB_ICONQUESTION,
                )
            };
            let current = CANVASES.with_borrow_mut(|all| {
                let Some(c) = all.get_mut(&hwnd).filter(|c| c.bmp == bitmap) else {
                    return false;
                };
                let Some(session) = &mut c.editor.reedit else {
                    return false;
                };
                session.prompting = false;
                session.saving.is_none()
                    && session.layout.epoch == epoch
                    && !c.editor.busy()
                    && !c.editor.composing
                    && c.editor.content_key() == key
            });
            if !current {
                return;
            }
            if writable && answer == IDYES {
                save_history(hwnd, true, false);
                return;
            }
            if answer != (if writable { IDNO } else { IDYES }) {
                return;
            }
        }
    }
    unsafe {
        DestroyWindow(hwnd);
    }
}

// Only the export slot owned by this editor can complete a Ctrl+S.
// A newer edit while the worker writes must survive a delayed success.
pub(super) fn saved(hwnd: HWND, success: bool, target: Option<gallery::Edit>) -> bool {
    CANVASES.with_borrow_mut(|all| {
        let Some(c) = all.get_mut(&hwnd) else {
            return false;
        };
        let Some(session) = &mut c.editor.reedit else {
            return false;
        };
        let Some((key, close)) = session.saving.take() else {
            return false;
        };
        if !success {
            return false;
        }
        if let Some(copy) = target {
            session.document = Some(copy);
            session.is_copy = true;
        }
        session.clean = key;
        close && !c.editor.busy() && !c.editor.composing && c.editor.content_key() == key
    })
}

pub(super) fn track_save(c: &mut Canvas, close: bool) {
    let key = c.editor.content_key();
    if let Some(session) = &mut c.editor.reedit {
        session.saving = Some((key, close));
    }
}

pub(super) fn saving(c: &Canvas) -> bool {
    c.editor
        .reedit
        .as_ref()
        .is_some_and(|s| s.saving.is_some() || s.prompting)
}

// Prompt only for a verified newer head. A missing, replaced or locked file
// is an error, never permission to recreate an entry the user deleted.
pub(super) fn conflict(hwnd: HWND) -> bool {
    if !session::foreground(hwnd) || !gallery::enabled() {
        return false;
    }
    let Some((bitmap, key, close, epoch)) = CANVASES.with_borrow_mut(|all| {
        let c = all.get_mut(&hwnd)?;
        if c.editor.busy() || c.editor.composing || c.editor.skip_history {
            return None;
        }
        let current = c.editor.content_key();
        let s = c.editor.reedit.as_mut()?;
        let (key, close) = s.saving.take()?;
        if s.prompting || key != current {
            return None;
        }
        s.prompting = true;
        Some((c.bmp, key, close, s.layout.epoch))
    }) else {
        return false;
    };
    let answer = unsafe {
        MessageBoxW(
            hwnd,
            wide(pick(
                "无法追加到原版本。将当前修改另存为新的截图历史记录吗？选择“否”继续编辑。",
                "The original version cannot be updated. Save your changes as a new history entry? Choose No to keep editing.",
                "無法附加至原版本。要將目前修改另存為新的截圖歷史記錄嗎？選擇「否」繼續編輯。",
            )).as_ptr(),
            wide(tr("截图历史")).as_ptr(),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
        )
    };
    let Some(current) = CANVASES.with_borrow_mut(|all| {
        let c = all.get_mut(&hwnd).filter(|c| c.bmp == bitmap)?;
        let s = c.editor.reedit.as_mut()?;
        s.prompting = false;
        Some(
            s.saving.is_none()
                && s.layout.epoch == epoch
                && !c.editor.busy()
                && !c.editor.composing
                && c.editor.content_key() == key,
        )
    }) else {
        // The dialog's nested message loop already closed this editor.
        return true;
    };
    if current && answer == IDYES && session::foreground(hwnd) {
        save_history(hwnd, close, true);
        return true;
    }
    false
}

pub(super) fn save_history(hwnd: HWND, close: bool, copy: bool) {
    if !session::foreground(hwnd) {
        return;
    }
    update(hwnd, |c| {
        if c.editor.busy()
            || c.editor.composing
            || c.editor
                .reedit
                .as_ref()
                .is_none_or(|s| s.target.is_some() || s.prompting || s.saving.is_some())
        {
            return;
        }
        output_style::enforce_budget(c);
        c.editor.status = Some(if c.editor.skip_history {
            "本次不记录已开启，未写入截图历史"
        } else if !gallery::enabled() {
            "截图历史已关闭，未保存"
        } else if let Some(document) = c.editor.reedit.as_ref().and_then(|s| s.document.as_ref())
            && let Some(image) = Snapshot::finished(c)
        {
            let layers = match layers(c, document) {
                Ok(layers) => layers,
                Err(message) => {
                    c.editor.status = Some(message);
                    return;
                }
            };
            let marked = c.editor.marked();
            let message = if copy {
                pick(
                    "已另存并切换到副本",
                    "Saved and switched to the copy",
                    "已另存並切換至副本",
                )
            } else if document.flat_only || (layers.is_none() && marked) {
                "已保存合成图，标注不可单独编辑"
            } else {
                "已保存到截图历史，原图保留"
            };
            let source = if copy && layers.is_some() {
                gallery::Base::capture(c)
            } else {
                None
            };
            let revision = document.request(layers);
            match export::history_job(hwnd, message, move || {
                if copy {
                    revision.save_copy(image.frame(), image.alpha, source, marked)
                } else {
                    revision.save(image.frame(), image.alpha, false)
                }
            }) {
                Ok(()) => {
                    track_save(c, close);
                    "正在保存版本…"
                }
                Err(message) => message,
            }
        } else {
            "无法生成截图，原图保留"
        });
    });
    unsafe {
        SetTimer(hwnd, FEEDBACK, 2200, None);
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

// Preserve the visible content position even when the output adds a border.
pub(super) fn place_history_pin(c: &Canvas, pin: &mut Canvas) {
    let v = c.image_view();
    let content = c.editor.output.plan(c.selection).content;
    let sx = |n| scaled(n, v.w, c.selection.w);
    let sy = |n| scaled(n, v.h, c.selection.h);
    pin.screen = Area {
        x: c.screen.x + v.x - sx(content.x),
        y: c.screen.y + v.y - sy(content.y),
        w: sx(pin.selection.w).max(1),
        h: sy(pin.selection.h).max(1),
    };
}

pub(super) fn open(hwnd: HWND) {
    let Some(id) = pin::interactive_id(hwnd) else {
        return;
    };
    if ocr::protect_proof(hwnd) {
        return;
    }
    if let Some(other) =
        CANVASES.with_borrow(|all| all.iter().find_map(|(h, c)| (!c.pinned).then_some(*h)))
    {
        if !session::resume() && !reflow::recover(other) {
            unsafe {
                SetForegroundWindow(other);
            }
        }
        return;
    }
    let target = Target { hwnd, id };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as _,
        ..Default::default()
    };
    unsafe {
        if GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info) == 0 {
            return;
        }
        let edit = CANVASES.with_borrow(|all| make_editor(all.get(&hwnd)?, target, info.rcWork));
        let Some(edit) = edit else {
            crate::tools::surface_notice("无法打开重新标注，原贴图已保留");
            return;
        };
        if !target.current() || !session::foreground(hwnd) {
            return;
        }
        let owner = GetWindow(hwnd, GW_OWNER);
        ShowWindow(hwnd, SW_HIDE);
        if show(owner, false, edit).is_null() {
            target.reveal();
            crate::tools::surface_notice("无法显示重新标注窗口，原贴图已保留");
        }
    }
}

// A real window region keeps the gap around a narrow pin and its toolbar
// transparent and click-through. No desktop capture is needed to fill it.
pub(super) fn shape(hwnd: HWND) -> bool {
    let regions = CANVASES.with_borrow_mut(|all| {
        let c = all.get_mut(&hwnd)?;
        let view = c.editor.reedit.as_ref()?.view;
        let [skip, hint] = c.history_bounds();
        let [main, properties] = c.strip_panels();
        let next = [
            Some(view),
            main,
            properties,
            c.editor
                .palette
                .as_ref()
                .map(|p| p.bounds())
                .or_else(|| c.output_panel.as_ref().map(output_style::Panel::bounds)),
            editor::watermark::bounds(c),
            skip,
            hint,
            c.editor.reedit.as_ref()?.header,
        ];
        let session = c.editor.reedit.as_mut()?;
        if session.region == Some(next) {
            return None;
        }
        session.region = Some(next);
        Some(next)
    });
    let Some(regions) = regions else { return true };
    unsafe {
        let region = CreateRectRgn(0, 0, 0, 0);
        if region.is_null() {
            return false;
        }
        for a in regions.into_iter().flatten() {
            let patch = CreateRectRgn(a.x, a.y, a.x + a.w, a.y + a.h);
            if patch.is_null() {
                DeleteObject(region);
                return false;
            }
            let ok = CombineRgn(region, region, patch, RGN_OR) != 0;
            DeleteObject(patch);
            if !ok {
                DeleteObject(region);
                return false;
            }
        }
        if SetWindowRgn(hwnd, region, 1) == 0 {
            DeleteObject(region);
            return false;
        }
        true
    }
}

pub(super) fn detach(hwnd: HWND) {
    let removed = CANVASES.with_borrow_mut(|all| all.remove(&hwnd));
    let Some(c) = removed else {
        return;
    };
    if let Some(session) = &c.editor.reedit {
        if let Some(target) = session.target {
            target.reveal();
        }
    } else if c.pinned {
        pin::group::retire(&c.editor.pin);
        let editing = CANVASES.with_borrow(|all| {
            all.iter().find_map(|(&h, other)| {
                let target = other.editor.reedit.as_ref()?.target?;
                (target.hwnd == hwnd && target.id == c.editor.pin.id).then_some(h)
            })
        });
        if let Some(editor) = editing {
            // The independent DIB belongs to the editor. A recycled HWND
            // must never consume it, even if the user confirms much later.
            reflow::request(editor, None);
            missing_notice(editor);
        }
    }
}

fn missing_notice(hwnd: HWND) {
    update(hwnd, |c| {
        c.editor.status = Some(pick(
            "原贴图已关闭，按 Ctrl+S 另存 PNG",
            "Original pin closed. Ctrl+S saves a PNG.",
            "原貼圖已關閉，按 Ctrl+S 另存 PNG",
        ));
    });
    unsafe {
        InvalidateRect(hwnd, null_mut(), 0);
    }
}

fn position(old: &Canvas, new: &mut Canvas) {
    let before = old
        .editor
        .document
        .as_ref()
        .map_or(old.selection, |d| d.content);
    let after = new
        .editor
        .document
        .as_ref()
        .map_or(new.selection, |d| d.content);
    let axis = |pos: i32, visible: i32, source: i32, previous: i32, next: i32, span: i32| {
        let ratio = |n: i32| scaled(n, visible, source);
        (pos + ratio(previous) - ratio(next), ratio(span).max(1))
    };
    let (x, w) = axis(
        old.screen.x,
        old.screen.w,
        old.selection.w,
        before.x,
        after.x,
        new.selection.w,
    );
    let (y, h) = axis(
        old.screen.y,
        old.screen.h,
        old.selection.h,
        before.y,
        after.y,
        new.selection.h,
    );
    new.screen = Area { x, y, w, h };
    new.zoom = old.zoom;
    new.zoom.interrupt();
    new.editor.pin = pin::renew(&old.editor.pin);
    long_view::after_edit(old, new, before, after);
}

// Recognition uses a separate, undecorated result. The editor's shaped
// window must not be converted to a pin or orphan the hidden original.
pub(super) fn recognize(hwnd: HWND, action: Action) -> bool {
    let view = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        let v = c.editor.reedit.as_ref()?.view;
        Some(Area {
            x: c.screen.x + v.x,
            y: c.screen.y + v.y,
            ..v
        })
    });
    let Some(view) = view else {
        return false;
    };
    if !session::foreground(hwnd) {
        return true;
    }
    let result = CANVASES.with_borrow(|all| {
        let c = all.get(&hwnd)?;
        let mut result = Snapshot::recognition(c)?.into_pin(c)?;
        result.screen = view;
        result.editor.skip_history = c.editor.skip_history;
        Some(result)
    });
    let Some(result) = result else {
        crate::tools::surface_notice("无法生成识字图片");
        return true;
    };
    unsafe {
        let window = show(GetWindow(hwnd, GW_OWNER), false, result);
        if window.is_null() {
            return true;
        }
        pin::change(window, pin::Request::Place(view));
        if pin::interactive_id(window).is_some() {
            DestroyWindow(hwnd);
            SetForegroundWindow(window);
            ocr::run(window, action);
        }
    }
    true
}

pub(super) fn confirm(
    hwnd: HWND,
    action: Action,
    copy_start: Option<(u32, HWND)>,
    private_copy: bool,
) -> bool {
    let target = CANVASES.with_borrow(|all| all.get(&hwnd)?.editor.reedit.as_ref()?.target);
    let Some(target) = target else { return false };
    if !target.current() {
        missing_notice(hwnd);
        return true;
    }
    if !session::foreground(hwnd) || ocr::protect_proof(target.hwnd) {
        return true;
    }
    session::changed(hwnd);
    let prior = copy_start
        .unwrap_or_else(|| unsafe { (GetClipboardSequenceNumber(), GetClipboardOwner()) });
    let mut replacement = CANVASES.with_borrow(|all| {
        let source = all.get(&hwnd)?;
        let mut result = Snapshot::finished(source)?.into_pin(source)?;
        result.editor.skip_history = source.editor.skip_history;
        retain(source, &mut result);
        position(all.get(&target.hwnd)?, &mut result);
        Some(result)
    });
    let failure = |reason: &'static str| {
        update(hwnd, |c| c.editor.status = Some(reason));
        unsafe {
            InvalidateRect(hwnd, null_mut(), 0);
        }
    };
    let Some(next) = replacement.as_mut() else {
        failure("无法更新贴图，原图已保留");
        return true;
    };
    // In an edit session, Copy and Enter are confirmation gestures. Only
    // the explicit pin-and-copy command also writes to the clipboard.
    if action == Action::PinCopy {
        let result = dib::Packed::render(next)
            .ok_or("无法生成剪贴板图片")
            .and_then(|p| p.publish(hwnd, prior, private_copy || next.editor.skip_history));
        if let Err(reason) = result {
            failure(reason);
            return true;
        }
    }
    // Clipboard publication can dispatch nested messages before replacement.
    if !target.current() || !session::foreground(hwnd) || ocr::protect_proof(target.hwnd) {
        return true;
    }
    ocr::close_text(target.hwnd);
    let area = next.screen;
    let previous = CANVASES.with_borrow_mut(|all| {
        let current = all.get_mut(&target.hwnd)?;
        if current.editor.pin.id != target.id {
            return None;
        }
        Some(std::mem::replace(current, replacement.take()?))
    });
    let Some(previous) = previous else {
        return true;
    };
    unsafe {
        if SetWindowPos(
            target.hwnd,
            HWND_TOPMOST,
            area.x,
            area.y,
            area.w,
            area.h,
            SWP_NOACTIVATE,
        ) == 0
        {
            update(target.hwnd, |c| *c = previous);
            failure("无法调整贴图位置，原图已保留");
            return true;
        }
        pin::group::retire(&previous.editor.pin);
        live::remove(target.hwnd);
        ocr::detach(target.hwnd);
        update(hwnd, |c| c.editor.reedit = None);
        DestroyWindow(hwnd);
        if let Some(id) = pin::interactive_id(target.hwnd) {
            Target {
                hwnd: target.hwnd,
                id,
            }
            .reveal();
        }
    }
    true
}
