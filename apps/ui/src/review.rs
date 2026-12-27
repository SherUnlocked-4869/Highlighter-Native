//! A single, ordinary GPUI window owns the picture and the virtualized
//! translation. The pin stays available until the first image is painted.
use super::*;
use crate::palette::Palette;
use gpui::{AnyElement, KeyDownEvent, ListOffset, WeakEntity};
use highlighter_host::comparison::{ReadingPosition, Request, Row, Update, image::Image};
use picture::Picture;
use platform_win::{locale::tr, tr_format};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::*,
    System::DataExchange::GetClipboardSequenceNumber,
    UI::WindowsAndMessaging::*,
};
mod audit;
mod batch;
#[cfg(all(test, todo_view_tests))]
mod fixture;
pub(crate) mod image_translation;
mod layout;
mod picture;
pub(crate) mod proofread;
mod reader;
mod text;

fn row_index(items: &[Row], id: usize) -> Option<usize> {
    items.iter().position(|item| item.id == id)
}

fn next_missing(items: &[Row], active: usize) -> Option<usize> {
    let start = row_index(items, active).map_or(0, |i| i + 1);
    items[start..]
        .iter()
        .chain(&items[..start])
        .find(|row| row.missing())
        .map(|row| row.id)
}

fn dimensions([left, top, right, bottom]: [i32; 4]) -> Option<(i32, i32)> {
    let width = right.checked_sub(left)?;
    let height = bottom.checked_sub(top)?;
    (width > 0 && height > 0).then_some((width, height))
}

// Resize only after releasing the GPUI entity borrow. SetWindowPos can
// dispatch WM_SIZE and WM_DPICHANGED synchronously on this thread.
fn place(hwnd: HWND, rect: [i32; 4], raise: bool) {
    if let Some((width, height)) = dimensions(rect) {
        unsafe {
            SetWindowPos(
                hwnd,
                if raise {
                    HWND_TOPMOST
                } else {
                    std::ptr::null_mut()
                },
                rect[0],
                rect[1],
                width,
                height,
                SWP_NOACTIVATE | SWP_NOOWNERZORDER | if raise { 0 } else { SWP_NOZORDER },
            );
        }
    }
}

// The host expects screen coordinates. For a maximized window Windows
// maintains the restored frame in workspace coordinates, including after
// Win+Shift+Arrow moves it to a monitor with a different DPI.
fn normal_rect(w: &Window) -> Option<[i32; 4]> {
    let hwnd = home::handle(w)?;
    let mut r = RECT::default();
    if unsafe { IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0 } {
        let mut placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            if GetWindowPlacement(hwnd, &mut placement) == 0
                || GetMonitorInfoW(monitor, &mut info) == 0
            {
                return None;
            }
        }
        let dx = info.rcWork.left - info.rcMonitor.left;
        let dy = info.rcWork.top - info.rcMonitor.top;
        r = placement.rcNormalPosition;
        r.left += dx;
        r.right += dx;
        r.top += dy;
        r.bottom += dy;
    } else if unsafe { GetWindowRect(hwnd, &mut r) == 0 } {
        return None;
    }
    let rect = [r.left, r.top, r.right, r.bottom];
    dimensions(rect).map(|_| rect)
}

fn options(
    cx: &App,
    [left, top, right, bottom]: [i32; 4],
    activate: bool,
) -> Option<WindowOptions> {
    let (width, height) = dimensions([left, top, right, bottom])?;
    let rect = RECT {
        left,
        top,
        right,
        bottom,
    };
    let monitor = unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST) };
    let display = cx
        .displays()
        .into_iter()
        .find(|d| u64::from(d.id()) == monitor as u64)
        .or_else(|| home::display(cx))?;
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let scale = if unsafe { GetMonitorInfoW(monitor, &mut info) } != 0 {
        (info.rcMonitor.right - info.rcMonitor.left) as f32 / f32::from(display.bounds().size.width)
    } else {
        1.
    };
    let area = display.visible_bounds();
    let width = px(width as f32 / scale).min(area.size.width);
    let height = px(height as f32 / scale).min(area.size.height);
    let x = px(left as f32 / scale);
    let y = px(top as f32 / scale)
        .max(area.top())
        .min(area.bottom() - height);
    Some(WindowOptions {
        display_id: Some(display.id()),
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            gpui::point(x.max(area.left()).min(area.right() - width), y),
            size(width, height),
        ))),
        focus: activate,
        is_minimizable: true,
        is_resizable: true,
        window_min_size: Some(size(
            px(350.).min(area.size.width),
            px(500.).min(area.size.height),
        )),
        titlebar: Some(TitlebarOptions {
            title: Some("双语对照".into()),
            ..Default::default()
        }),
        ..Default::default()
    })
}

pub(super) fn launch() {
    let Ok((mut input, mut output)) = platform_win::session::paragraph_editor() else {
        return;
    };
    let Ok(Update::Open {
        owner,
        image,
        activate,
        resume,
        rect,
        active,
        items,
        error,
    }) = Update::receive(&mut input)
    else {
        return;
    };
    let Some(first) = row_index(&items, active) else {
        return;
    };
    if items.len() > 2048 || unsafe { IsWindow(owner as HWND) } == 0 {
        return;
    }
    let Ok(image) = Image::open(image) else {
        return;
    };
    let topmost = unsafe { GetWindowLongW(owner as HWND, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0 };
    let (commands, queue) = async_channel::bounded::<Request>(8);
    let (send, updates) = async_channel::bounded::<Update>(8);
    if std::thread::Builder::new()
        .name("review-read".into())
        .spawn(move || {
            while let Ok(event) = Update::receive(&mut input) {
                if send.send_blocking(event).is_err() {
                    break;
                }
            }
        })
        .is_err()
    {
        return;
    }
    if std::thread::Builder::new()
        .name("review-write".into())
        .spawn(move || {
            while let Ok(action) = queue.recv_blocking() {
                if action.send(&mut output).is_err() {
                    break;
                }
            }
        })
        .is_err()
    {
        return;
    }
    gpui_platform::application().run(move |cx: &mut App| {
        input::bind(cx);
        let Some(options) = options(cx, rect, activate) else {
            cx.quit();
            return;
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let window = cx.open_window(options, move |w, cx| {
            cx.new(|cx: &mut Context<Review>| {
                window_frame::install(w, cx, Some("双语对照"));
                platform_win::draft::mark(home::handle(w), false, false);
                let view = cx.weak_entity();
                w.on_window_should_close(cx, move |w, cx| {
                    view.update(cx, |this, cx| {
                        this.close_to_pin(w, cx);
                        false
                    })
                    .unwrap_or(true)
                });
                cx.observe_window_bounds(w, |view, w, cx| {
                    if let Some(edit) = &view.edit {
                        edit.input.update(cx, |input, cx| {
                            input.set_rows(edit_lines(w));
                            cx.notify();
                        });
                    }
                })
                .detach();
                cx.observe_window_appearance(w, |_, w, cx| {
                    Palette::load(w);
                    cx.notify();
                })
                .detach();
                cx.observe_window_activation(w, |view, w, cx| {
                    if w.is_window_active() {
                        Palette::load(w);
                        cx.notify();
                    } else {
                        view.split_drag = None;
                        view.selection.release();
                    }
                })
                .detach();
                let focus = cx.focus_handle();
                w.focus(&focus, cx);
                let list = ListState::new(items.len(), ListAlignment::Top, px(180.));
                let top = resume.filter(|s| s.active == active).and_then(|s| {
                    Some(ListOffset {
                        item_ix: row_index(&items, s.first)?,
                        offset_in_item: px(s.offset.clamp(0., 1_000_000.)),
                    })
                });
                list.scroll_to(top.unwrap_or(ListOffset {
                    item_ix: first,
                    offset_in_item: px(0.),
                }));
                let weak = cx.entity().downgrade();
                list.set_scroll_handler(move |_, _, cx| {
                    // ListState is still borrowed here. Read the latest scroll
                    // position once per draw, after any other wheel events.
                    let weak = weak.clone();
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.pending_scroll = true;
                            cx.notify();
                        });
                    });
                });
                let hwnd = home::handle(w).map(|h| h as usize);
                cx.spawn_in(w, async move |this, cx| {
                    if let Some(hwnd) = hwnd {
                        place(hwnd as HWND, rect, topmost);
                    }
                    while let Ok(event) = updates.recv().await {
                        if let Some(handle) = hwnd {
                            let handle = handle as HWND;
                            // Move and visibility changes may re-enter the
                            // window. Never issue them inside view.update_in.
                            match event {
                                Update::Place(target) => {
                                    place(handle, target, false);
                                    continue;
                                }
                                Update::Focus(..) => unsafe {
                                    if IsIconic(handle) != 0 {
                                        ShowWindow(handle, SW_RESTORE);
                                    } else if IsWindowVisible(handle) == 0 {
                                        ShowWindow(handle, SW_SHOWNA);
                                    }
                                },
                                Update::Hide => unsafe {
                                    ShowWindow(handle, SW_HIDE);
                                },
                                _ => {}
                            }
                        }
                        if this
                            .update_in(cx, |view, w, cx| view.receive(event, w, cx))
                            .is_err()
                        {
                            return;
                        }
                    }
                    let _ = this.update_in(cx, |_, w, _| w.remove_window());
                })
                .detach();
                let mut picture = Picture::new(image, resume);
                if top.is_none() && (first != 0 || resume.is_some()) {
                    picture.reveal(items[first].bounds);
                }
                Review {
                    focus,
                    list,
                    active,
                    items,
                    commands,
                    edit: None,
                    status: error.unwrap_or_default(),
                    batch: batch::Batch::default(),
                    checks: audit::Checks::default(),
                    font: resume.map_or(16, |s| s.font.clamp(14, 26)),
                    source: resume.is_some_and(|s| s.source),
                    pending_scroll: false,
                    selection: text::Selection::default(),
                    hidden: false,
                    initial_rect: rect,
                    split: resume.map_or(0.5, |p| p.split.clamp(0.15, 0.85)),
                    split_drag: None,
                    picture,
                    announced: false,
                    returning: false,
                }
            })
        });
        cx.spawn(async move |cx| {
            if window.await.is_ok() {
                if activate {
                    cx.update(|cx| cx.activate(true));
                }
            } else {
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

fn edit_lines(w: &Window) -> usize {
    if layout::panes(w, 0.5).stacked || w.viewport_size().height < px(410.) {
        3
    } else {
        5
    }
}

struct Edit {
    id: usize,
    input: Entity<input::TextInput>,
    saving: bool,
}

struct Review {
    focus: FocusHandle,
    list: ListState,
    // Active and edited IDs intentionally survive insertion ahead of them.
    active: usize,
    items: Vec<Row>,
    commands: async_channel::Sender<Request>,
    edit: Option<Edit>,
    status: String,
    batch: batch::Batch,
    checks: audit::Checks,
    font: u8,
    source: bool,
    pending_scroll: bool,
    selection: text::Selection,
    hidden: bool,
    initial_rect: [i32; 4],
    split: f32,
    split_drag: Option<layout::DividerDrag>,
    picture: Picture,
    announced: bool,
    returning: bool,
}

#[derive(Clone, Copy)]
enum Op {
    Source,
    Translation,
    Edit,
    Save,
    Cancel,
    Retry,
    Restore,
    Check,
    ClearChecks,
    SetSkipped(bool),
    Resume,
    RetryMissing,
    NextMissing,
    NextAudit,
    IgnoreAudit,
    ToggleSource,
    Font(i8),
    Copy(CopyMode),
}

#[derive(Clone, Copy)]
enum CopyMode {
    Source,
    Translation,
    Both,
}

fn copy_document(items: &[Row], which: CopyMode) -> String {
    let mut out = String::new();
    for (i, item) in items.iter().enumerate() {
        if i != 0 {
            out.push_str("\r\n\r\n");
        }
        // Excluded paragraphs still occupy their original place. A bilingual
        // copy includes the source just once, even if a saved translation exists.
        if item.skipped {
            out.push_str(&item.source);
            continue;
        }
        if matches!(which, CopyMode::Source | CopyMode::Both) {
            out.push_str(&item.source);
        }
        if matches!(which, CopyMode::Both) {
            out.push_str("\r\n");
        }
        if !matches!(which, CopyMode::Source) {
            if item.missing() {
                out.push('[');
                out.push_str(tr("待翻译"));
                out.push(']');
            } else {
                out.push_str(&item.translation);
            }
        }
    }
    out
}

impl Review {
    fn follow_picture(&mut self, id: usize, cx: &mut Context<Self>) {
        if self.edit.is_none() && !self.returning && !self.hidden {
            self.reveal(id);
            cx.notify();
        }
    }

    fn point_to_image(&mut self, id: usize) {
        if let Some(index) = row_index(&self.items, id) {
            self.active = id;
            self.picture.reveal(self.items[index].bounds);
        }
    }

    fn reveal(&mut self, id: usize) {
        let Some(i) = row_index(&self.items, id) else {
            return;
        };
        self.pending_scroll = false;
        self.active = id;
        let viewport = self.list.viewport_bounds();
        // scroll_to_reveal_item uses measured heights. A jump to a far,
        // unmeasured or taller-than-window paragraph must start at its top.
        if !self
            .list
            .bounds_for_item(i)
            .is_some_and(|b| b.top() >= viewport.top() && b.bottom() <= viewport.bottom())
        {
            self.list.scroll_to(ListOffset {
                item_ix: i,
                offset_in_item: px(0.),
            });
        }
    }

    fn receive(&mut self, event: Update, w: &mut Window, cx: &mut Context<Self>) {
        match event {
            Update::Focus(id, position) => {
                if self.hidden
                    && let Some(pos) = position
                {
                    self.picture.resume(pos.zoom, pos.origin);
                }
                if self.edit.is_none() && (!self.hidden || self.active != id) {
                    self.reveal(id);
                    self.point_to_image(id);
                }
                if self.hidden {
                    self.announced = false;
                }
                self.returning = false;
                self.hidden = false;
                w.activate_window();
                if let Some(edit) = self.edit.as_ref().filter(|e| !e.saving) {
                    w.focus(&edit.input.focus_handle(cx), cx);
                } else {
                    w.focus(&self.focus, cx);
                }
                w.refresh();
            }
            Update::Scroll(id) if !self.hidden && self.edit.is_none() => {
                self.reveal(id);
                self.point_to_image(id);
            }
            Update::Hide => {
                self.hidden = true;
                self.announced = false;
                self.returning = false;
                self.split_drag = None;
                self.picture.release(w, cx);
                self.pending_scroll = false;
                self.selection.release();
                if self.edit.is_none() {
                    self.acknowledge_hide(cx);
                }
            }
            Update::Rows { items, error } if !items.is_empty() && items.len() <= 2048 => {
                self.pending_scroll = false;
                self.checks.refresh(&self.items, &items);
                self.batch.refresh(&items, error.is_none());
                let mut top = self.list.logical_scroll_top();
                let anchor = self.items.get(top.item_ix).map(|r| r.id);
                if row_index(&items, self.active).is_none() {
                    self.active = items[0].id;
                }
                let same_order = self
                    .items
                    .iter()
                    .map(|r| r.id)
                    .eq(items.iter().map(|r| r.id));
                if same_order {
                    if self.items.iter().zip(&items).any(|(a, b)| {
                        a.skipped != b.skipped
                            || a.source != b.source
                            || a.translation != b.translation
                    }) {
                        self.selection.clear();
                    }
                    self.list.remeasure();
                } else {
                    self.selection.clear();
                    self.list.reset(items.len());
                    top.item_ix = anchor.and_then(|id| row_index(&items, id)).unwrap_or(0);
                    self.list.scroll_to(top);
                }
                self.items = items;
                self.status = error.unwrap_or_default();
            }
            Update::Changed {
                index: id,
                item,
                error,
                saved,
            } if id == item.id => {
                let Some(i) = row_index(&self.items, id) else {
                    return;
                };
                let checks = batch::visible(&self.items);
                if self.items[i].translation != item.translation
                    || self.items[i].skipped != item.skipped
                {
                    self.selection.clear();
                }
                self.checks.changed(id);
                self.items[i] = item;
                self.batch.refresh(&self.items, error.is_none());
                if checks == batch::visible(&self.items) {
                    self.list.remeasure_items(i..i + 1);
                } else {
                    self.list.remeasure();
                }
                self.status = error.unwrap_or_default();
                if let Some(edit) = self.edit.as_mut().filter(|e| e.id == id && e.saving) {
                    if saved {
                        self.dismiss(w, cx);
                        if self.hidden {
                            self.acknowledge_hide(cx);
                        }
                    } else {
                        edit.saving = false;
                        w.focus(&edit.input.focus_handle(cx), cx);
                    }
                }
            }
            _ => return,
        }
        cx.notify();
    }

    fn position(&self) -> ReadingPosition {
        let top = self.list.logical_scroll_top();
        let (zoom, origin) = self.picture.position();
        ReadingPosition {
            active: self.active,
            first: self.items.get(top.item_ix).map_or(self.active, |r| r.id),
            offset: f32::from(top.offset_in_item),
            font: self.font,
            source: self.source,
            split: self.split,
            zoom,
            origin,
        }
    }

    fn close_to_pin(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.edit.is_some() {
            self.status = "请先保存或取消本段修改".into();
            cx.notify();
        } else {
            self.return_to_pin(false, w, cx);
        }
    }

    fn return_to_pin(&mut self, original: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.returning || self.hidden {
            return;
        }
        self.pending_scroll = false;
        let request = Request::Return {
            original,
            position: self.position(),
            rect: normal_rect(w).unwrap_or(self.initial_rect),
            draft: self.edit.is_some(),
        };
        // Keep the only visible surface until the host has brought back
        // its pin. A live editor is parked and can later rejoin the session.
        self.returning = self.submit(request);
        cx.notify();
    }

    fn acknowledge_hide(&self, cx: &mut Context<Self>) {
        // Do not lose this handshake to a momentarily full outgoing queue.
        let commands = self.commands.clone();
        let position = self.position();
        cx.spawn(async move |_, _| {
            let _ = commands.send(Request::Hidden(position)).await;
        })
        .detach();
    }

    fn apply_scroll(&mut self) {
        if std::mem::take(&mut self.pending_scroll)
            && self.edit.is_none()
            && !self.returning
            && let Some(i) = Self::scroll_anchor(&self.list, self.items.len())
            && self.items[i].id != self.active
        {
            self.point_to_image(self.items[i].id);
        }
    }

    fn scroll_anchor(list: &ListState, count: usize) -> Option<usize> {
        let top = list.logical_scroll_top();
        if top.item_ix >= count {
            // ListState::scroll_to_end uses the index just past the last
            // paragraph until the list is measured again.
            return count.checked_sub(1);
        }
        if top.item_ix == 0 && top.offset_in_item <= px(1.) {
            return Some(0);
        }
        let viewport = list.viewport_bounds();
        let last = count - 1;
        if list
            .bounds_for_item(last)
            .is_some_and(|b| b.bottom() <= viewport.bottom() + px(1.))
        {
            return Some(last);
        }
        let marker = viewport.top() + viewport.size.height * 0.28;
        let mut i = top.item_ix;
        while i < last && list.bounds_for_item(i).is_some_and(|b| b.bottom() < marker) {
            i += 1;
        }
        Some(i)
    }

    fn submit(&mut self, action: Request) -> bool {
        self.status.clear();
        if self.commands.try_send(action).is_err() {
            self.status = "操作未完成".into();
            return false;
        }
        true
    }

    fn copy(&mut self, text: String, cx: &mut Context<Self>) {
        let previous = unsafe { GetClipboardSequenceNumber() };
        if !text.is_empty() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        }
        self.status = if unsafe { GetClipboardSequenceNumber() } != previous {
            "已复制"
        } else {
            "操作未完成"
        }
        .into();
        cx.notify();
    }

    fn dismiss(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.edit = None;
        platform_win::draft::mark(home::handle(w), false, false);
        w.focus(&self.focus, cx);
        cx.notify();
    }

    fn act(&mut self, id: usize, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        if self.returning || self.hidden {
            return;
        }
        let Some(i) = row_index(&self.items, id) else {
            return;
        };
        let item = &self.items[i];
        let editing = self.edit.is_some();
        let can_change = !editing && self.batch.count() == 0 && !self.batch.locked(&self.items);
        match op {
            Op::Copy(which) => self.copy(copy_document(&self.items, which), cx),
            Op::Source => self.copy(item.source.clone(), cx),
            Op::Translation if item.skipped => self.copy(item.source.clone(), cx),
            Op::Translation if !item.missing() => self.copy(item.translation.clone(), cx),
            Op::Check if !editing => {
                self.batch.toggle(&self.items, id);
                w.focus(&self.focus, cx);
            }
            Op::ClearChecks if !self.batch.pending => {
                self.batch.clear();
                w.focus(&self.focus, cx);
            }
            Op::SetSkipped(skipped) if !editing => {
                let ids = self.batch.targets(&self.items, skipped);
                if !ids.is_empty() {
                    self.batch.pending = self.submit(Request::SetSkipped { ids, skipped });
                }
            }
            Op::Resume if can_change && item.skipped => {
                self.batch.pending = self.submit(Request::SetSkipped {
                    ids: vec![id],
                    skipped: false,
                });
            }
            Op::ToggleSource => {
                self.source = !self.source;
                self.list.remeasure();
            }
            Op::Font(delta) => {
                self.font = self.font.saturating_add_signed(delta).clamp(14, 26);
                self.list.remeasure();
            }
            Op::Edit if can_change && !item.skipped => {
                let text = item.translation.clone();
                self.selection.clear();
                self.pending_scroll = false;
                let input = input::field(cx, w, "编辑译文", "", 1, text);
                input.update(cx, |field, _| field.multiline(edit_lines(w)));
                w.focus(&input.focus_handle(cx), cx);
                platform_win::draft::mark(home::handle(w), true, false);
                self.edit = Some(Edit {
                    id,
                    input,
                    saving: false,
                });
                self.status.clear();
                self.reveal(id);
            }
            Op::Save => {
                let Some(edit) = self.edit.as_ref().filter(|e| e.id == id && !e.saving) else {
                    return;
                };
                let field = edit.input.read(cx);
                if field.composing() {
                    return;
                }
                let text = field.query().to_owned();
                if text.trim().is_empty()
                    || text.encode_utf16().count() > 24000
                    || text.contains('\0')
                {
                    self.status = "请输入 1 至 24000 个字符的译文".into();
                } else if self.submit(Request::Edit(id, text)) {
                    if let Some(edit) = &mut self.edit {
                        edit.saving = true;
                    }
                    w.focus(&self.focus, cx);
                }
            }
            Op::Cancel if self.edit.as_ref().is_some_and(|e| !e.saving) => self.dismiss(w, cx),
            Op::Retry if can_change && !item.skipped => {
                if self.submit(Request::Retry(id)) {
                    self.batch.pending = true;
                    self.items[i].busy = true;
                    self.list.remeasure_items(i..i + 1);
                }
            }
            Op::RetryMissing if can_change && self.items.iter().any(Row::missing) => {
                self.batch.pending = self.submit(Request::RetryMissing);
            }
            Op::NextMissing if !editing => {
                if let Some(next) = next_missing(&self.items, id) {
                    self.selection.clear();
                    self.focus_row(next, w, cx);
                    self.reveal(next);
                }
            }
            Op::NextAudit if !editing => {
                if let Some(next) = self.checks.next(&self.items, id) {
                    self.selection.clear();
                    self.focus_row(next, w, cx);
                    self.reveal(next);
                }
            }
            Op::IgnoreAudit if !editing && self.checks.flagged(item) => {
                self.checks.ignore(item);
                self.list.remeasure_items(i..i + 1);
            }
            Op::Restore if can_change && !item.skipped && item.restorable => {
                self.batch.pending = self.submit(Request::Restore(id));
            }
            _ => return,
        }
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let mods = e.keystroke.modifiers;
        let key = e.keystroke.key.as_str();
        if let Some(edit) = &self.edit {
            if edit.input.read(cx).composing() {
                return;
            }
            let id = edit.id;
            match key {
                "escape" => self.close_to_pin(w, cx),
                "enter" if mods.control => self.act(id, Op::Save, w, cx),
                _ => return,
            }
        } else if mods.control {
            match key {
                "c" => {
                    if let Some(text) = self.selection.copy(&self.items) {
                        self.copy(text, cx);
                    } else {
                        self.act(self.active, Op::Translation, w, cx);
                    }
                }
                "a" => {
                    self.selection.all(&self.items);
                    cx.notify();
                }
                "+" | "=" => self.act(self.active, Op::Font(1), w, cx),
                "-" => self.act(self.active, Op::Font(-1), w, cx),
                _ => return,
            }
        } else if key == "escape" {
            if self.selection.clear() || (!self.batch.pending && self.batch.clear()) {
                cx.notify()
            } else {
                self.close_to_pin(w, cx)
            }
        } else {
            let page = (self.list.viewport_bounds().size.height - px(28.)).max(px(24.));
            match key {
                "up" => self.list.scroll_by(-px(38.)),
                "down" => self.list.scroll_by(px(38.)),
                "pageup" => self.list.scroll_by(-page),
                "pagedown" => self.list.scroll_by(page),
                "home" => self.list.scroll_to(ListOffset {
                    item_ix: 0,
                    offset_in_item: px(0.),
                }),
                "end" => self.list.scroll_to_end(),
                _ => return,
            }
            self.pending_scroll = true;
            cx.notify();
        }
        cx.stop_propagation();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn sample(id: usize, source: &str, translation: &str) -> Row {
        Row {
            id,
            bounds: [0, 0, 120, 24],
            kind: "body".into(),
            source: source.into(),
            translation: translation.into(),
            busy: false,
            skipped: false,
            edited: false,
            restorable: false,
            audit: None,
        }
    }

    #[test]
    fn keyboard_jumps_locate_paragraphs_before_layout() {
        let list = ListState::new(8, ListAlignment::Top, px(180.));
        assert_eq!(Review::scroll_anchor(&list, 8), Some(0));
        list.scroll_to(ListOffset {
            item_ix: 4,
            offset_in_item: px(0.),
        });
        assert_eq!(Review::scroll_anchor(&list, 8), Some(4));
        list.scroll_to_end();
        assert_eq!(Review::scroll_anchor(&list, 8), Some(7));
        list.reset(0);
        assert_eq!(Review::scroll_anchor(&list, 0), None);
    }

    #[test]
    fn insertions_preserve_ids_after_reordering() {
        let rows = vec![
            sample(3, "A", "甲"),
            sample(16, "B", "乙"),
            sample(0, "C", "丙"),
        ];
        assert_eq!(row_index(&rows, 0), Some(2));
        assert_eq!(row_index(&rows, 16), Some(1));
        assert_eq!(row_index(&rows, 1), None);
    }

    #[test]
    fn missing_navigation_follows_reading_order_and_wraps() {
        let rows = vec![
            sample(19, "A", ""),
            sample(2, "B", "乙"),
            sample(16, "C", ""),
        ];
        assert_eq!(next_missing(&rows, 19), Some(16));
        assert_eq!(next_missing(&rows, 16), Some(19));
        assert_eq!(next_missing(&rows[1..2], 2), None);
    }

    #[test]
    fn copy_retains_missing_slots_in_order() {
        let rows = vec![
            sample(5, "A", "甲"),
            sample(2, "B", ""),
            sample(16, "C", "丙"),
        ];
        let missing = format!("[{}]", tr("待翻译"));
        assert_eq!(
            copy_document(&rows, CopyMode::Translation),
            format!("甲\r\n\r\n{missing}\r\n\r\n丙")
        );
        assert_eq!(
            copy_document(&rows, CopyMode::Source),
            "A\r\n\r\nB\r\n\r\nC"
        );
        assert_eq!(
            copy_document(&rows, CopyMode::Both),
            format!("A\r\n甲\r\n\r\nB\r\n{missing}\r\n\r\nC\r\n丙")
        );
    }

    #[test]
    fn excluded_rows_do_not_participate_in_missing_navigation_or_duplicate_in_copy() {
        let mut rows = vec![
            sample(3, "first", "首段"),
            sample(9, "other", ""),
            sample(7, "last", ""),
        ];
        rows[0].skipped = true;
        rows[1].skipped = true;
        assert_eq!(next_missing(&rows, 3), Some(7));
        let missing = format!("[{}]", tr("待翻译"));
        assert_eq!(
            copy_document(&rows, CopyMode::Translation),
            format!("first\r\n\r\nother\r\n\r\n{missing}")
        );
        assert_eq!(
            copy_document(&rows, CopyMode::Both),
            format!("first\r\n\r\nother\r\n\r\nlast\r\n{missing}")
        );
        rows[2].skipped = true;
        assert_eq!(next_missing(&rows, 9), None);
        assert_eq!(
            copy_document(&rows, CopyMode::Both),
            copy_document(&rows, CopyMode::Source)
        );
        rows[0].skipped = false;
        rows[1].skipped = false;
        assert_eq!(next_missing(&rows, 3), Some(9));
        assert_eq!(
            copy_document(&rows, CopyMode::Translation),
            format!("首段\r\n\r\n{missing}\r\n\r\nlast")
        );
    }

    #[test]
    fn physical_target_can_have_negative_origin_but_not_negative_size() {
        assert_eq!(dimensions([-1300, -870, -900, -270]), Some((400, 600)));
        assert_eq!(dimensions([-100, 50, -101, 800]), None);
        assert_eq!(dimensions([i32::MIN, 0, i32::MAX, 100]), None);
    }
}
