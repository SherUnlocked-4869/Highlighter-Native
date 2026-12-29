//! The history page exists only while the user is on it. The virtual list
//! prefers cached HD tiles on entry and defers PNG work until scrolling settles.
use super::*;
use gpui::{RenderImage, WeakEntity};
use highlighter_host::{
    gallery::{self, Item, Source},
    image_pin::ImagePin,
};
use platform_win::locale::tr;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
};
use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;
mod bookmark;
mod capacity;
mod compare;
#[cfg(all(test, todo_view_tests))]
mod fixture;
mod index;
mod links;
mod peek;
mod pdf;
mod sheet;
mod thumbnails;
mod tone;
mod view;
mod viewer;
pub(super) use bookmark::Bookmark;
const PAGE: usize = 40;
type Tile = Arc<RenderImage>;
type Field = Entity<input::TextInput>;

// Repeated activation at the same coordinates may hit a different button
// after a list shrinks or a review replaces it. A keyboard click has no count.
fn current_click<T>(count: usize, shown: &Arc<T>, current: &Arc<T>) -> bool {
    count <= 1 && Arc::ptr_eq(shown, current)
}

fn repeated_action(key: &str, control: bool) -> bool {
    matches!(key, "escape" | "enter") || (key == "c" && control)
}

enum Removal {
    Items(Vec<Item>),
    History,
    Capacity(u64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Preview,
    Todo,
    Linked,
    Copy,
    Address,
    Edit,
    Select,
    Delete,
    Tag,
    Remove(usize),
    Ocr,
    InspectOcr,
}
struct Preview {
    document: Item,
    index: usize,
    item: Item,
    image: Tile,
    tone: Option<tone::View>,
    zoom: bool,
    width: u32,
    height: u32,
    scroll: gpui::ScrollHandle,
    scroll_dpi: std::cell::Cell<f32>,
}
pub(super) struct Gallery {
    directory: Option<gallery::DirectoryId>,
    resume: Option<Bookmark>,
    position: Option<bookmark::Position>,
    sync_query: Option<String>,
    items: Vec<Item>,
    rows: Vec<usize>,
    changed: motion::Pulse,
    changed_from: usize,
    waiting: motion::Waiting,
    departing: Option<(u64, std::time::Instant)>,
    loaded: usize,
    cols: usize,
    list: ListState,
    selected: HashSet<String>,
    query: Field,
    search: String,
    source: Option<Source>,
    filter: Option<String>,
    filters: filter_popup::Picker,
    tag: Option<(String, Field)>,
    thumbs: thumbnails::Thumbnails,
    loading: bool,
    // A missing directory can be a successful empty listing. Neither an
    // in-flight first read nor a failed one means there are zero captures.
    last_listing: Option<Result<(), &'static str>>,
    refresh_pending: bool,
    force_refresh: bool,
    index: index::State,
    busy: bool,
    focus: FocusHandle,
    target: Option<search::Highlight>,
    preview: Option<Preview>,
    comparison: Option<compare::Pair>,
    pdf: Option<pdf::Review>,
    sheet: Option<sheet::Review>,
    limit_mib: u32,
    space_options: bool,
    cleanup: Option<capacity::Review>,
    linked: Option<links::Inspector>,
    viewer: viewer::Viewer,
    trail: motion::Trail,
    message: String,
}
fn tile(data: image::RgbaImage) -> Tile {
    Arc::new(RenderImage::new([image::Frame::new(data)]))
}
fn decode(item: &Item) -> Result<image::RgbaImage, &'static str> {
    decode_compat(item, || false)
}

fn decode_compat(
    item: &Item,
    cancelled: impl Fn() -> bool,
) -> Result<image::RgbaImage, &'static str> {
    use image::ImageDecoder;
    if cancelled() {
        return Err("已取消");
    }
    if item.bytes > 140 * 1024 * 1024 {
        return Err("图片文件过大");
    }
    let path = item.original().ok_or("截图文件不存在")?;
    let mut reader = image::ImageReader::open(path).map_err(|_| "无法打开图片")?;
    reader.set_format(image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(item.width);
    limits.max_image_height = Some(item.height);
    limits.max_alloc = Some(180 * 1024 * 1024);
    reader.limits(limits);
    let decoder = reader.into_decoder().map_err(|_| "无法读取图片")?;
    if decoder.dimensions() != (item.width, item.height) {
        return Err("截图尺寸已改变");
    }
    let image = image::DynamicImage::from_decoder(decoder).map_err(|_| "图片解码失败")?;
    if cancelled() || item.original().is_none() {
        return Err("截图版本已变更或损坏，请刷新");
    }
    opaque_bgra(image.into_rgba8(), cancelled)
}

fn opaque_bgra(
    mut image: image::RgbaImage,
    cancelled: impl Fn() -> bool,
) -> Result<image::RgbaImage, &'static str> {
    // The capture history editor and CF_DIB expect opaque top-down BGRA.
    for row in image.rows_mut() {
        if cancelled() {
            return Err("已取消");
        }
        for p in row {
            let a = p[3] as u32;
            p.0.swap(0, 2);
            if a != 255 {
                for c in &mut p.0[..3] {
                    *c = (255 - (255 - u32::from(*c)) * a / 255) as u8
                }
                p[3] = 255;
            }
        }
    }
    Ok(image)
}

impl Gallery {
    fn history_panel(&self, cx: &Context<Self>) -> Div {
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
    }

    pub(super) fn new(w: &mut Window, cx: &mut Context<Self>, resume: Option<Bookmark>) -> Self {
        let query = input::field(
            cx,
            w,
            "搜索截图",
            "搜索来源、文件名、图中文字或标签",
            2,
            String::new(),
        );
        query.update(cx, |v, _| v.compact = true);
        cx.observe(&query, |this, field, cx| {
            let field = field.read(cx);
            if field.composing() {
                this.resume = None;
                this.position = None;
                return;
            }
            let text = field.query().trim().to_lowercase();
            if this.search != text {
                this.search = text;
                this.index.hits.clear();
                this.apply_filter(cx);
                this.search_ocr(cx);
                cx.notify();
            }
        })
        .detach();
        cx.observe_window_activation(w, |this, w, cx| {
            if w.is_window_active() {
                if this.preview.is_none() && !this.busy && !this.loading {
                    this.refresh(true, cx)
                } else {
                    this.refresh_pending = true;
                }
            } else {
                this.compare_blur(cx);
                this.hold_tone(false, cx);
                this.cancel_cut_drag(cx);
            }
        })
        .detach();
        cx.observe_window_visibility(w, |this, visibility, _, cx| {
            if visibility.is_visible() {
                cx.notify();
            } else {
                this.thumbs.pause();
                this.viewer.cancel_open();
                this.compare_blur(cx);
                this.hold_tone(false, cx);
                this.cancel_cut_drag(cx);
            }
        })
        .detach();
        updates::listen(
            w,
            highlighter_host::image_pin::HISTORY_CHANGED,
            cx,
            |this, cx| {
                this.refresh_pending = true;
                cx.notify();
            },
        );
        cx.on_release(|this, cx| {
            this.index.cancel_search();
            this.thumbs.pause();
            this.thumbs.retain(|_| false, cx);
            this.clear_preview(None, cx);
            this.release_comparison(cx);
            this.release_pdf(cx);
            this.release_sheet(cx);
        })
        .detach();
        let mut result = Self::empty(w, cx, resume, query, gallery::capacity_mib());
        result.refresh(false, cx);
        result
    }

    // Build the page independently of native notifications, preferences and
    // the first disk scan. TestPlatform supplies only in-memory inputs here.
    pub(super) fn empty(
        w: &mut Window,
        cx: &mut Context<Self>,
        resume: Option<Bookmark>,
        query: Field,
        limit_mib: u32,
    ) -> Self {
        let list = ListState::new(0, ListAlignment::Top, px(50.));
        let owner = cx.weak_entity();
        list.set_scroll_handler(move |_, _, cx| {
            // A late OCR match must never move the list after a manual scroll.
            let _ = owner.update(cx, |this, _| this.position = None);
        });
        Self {
            directory: None,
            resume,
            position: None,
            sync_query: None,
            items: vec![],
            rows: vec![],
            changed: Default::default(),
            changed_from: 0,
            waiting: Default::default(),
            departing: None,
            loaded: PAGE,
            cols: 1,
            list,
            selected: HashSet::new(),
            query,
            search: String::new(),
            source: None,
            filter: None,
            filters: filter_popup::Picker::new(w, cx),
            tag: None,
            thumbs: Default::default(),
            loading: false,
            last_listing: None,
            refresh_pending: false,
            force_refresh: false,
            index: index::State::default(),
            busy: false,
            focus: cx.focus_handle(),
            target: None,
            preview: None,
            comparison: None,
            pdf: None,
            sheet: None,
            limit_mib,
            space_options: false,
            cleanup: None,
            linked: None,
            viewer: Default::default(),
            trail: Default::default(),
            message: String::new(),
        }
    }
    pub(super) fn locate(&mut self, name: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        self.filters.close();
        self.release_comparison(cx);
        if self.sheet.is_some() && !self.busy {
            self.release_sheet(cx);
            self.message.clear();
        }
        self.target = None;
        if name == "截图历史" { return; }
        if name == "截图标签与搜索" {
            w.focus(&self.query.focus_handle(cx), cx);
        }
        // Never focus the destructive button. A second Enter must be harmless.
        self.target = Some(search::Highlight::new(name, None, cx));
        cx.notify();
    }

    // A deferred list callback can still fire after a modal review has paused
    // the grid. All grid work and entry points share the same exclusion.
    fn review_active(&self) -> bool {
        self.preview.is_some()
            || self.pdf.is_some()
            || self.cleanup.is_some()
            || self.comparison.is_some()
            || self.sheet.is_some()
            || self.linked.is_some()
            || self.inspecting_text()
    }

    fn refresh(&mut self, after_capture: bool, cx: &mut Context<Self>) {
        if self.review_active() {
            self.refresh_pending = true;
            return;
        }
        if self.loading || self.busy {
            return;
        }
        self.loading = true;
        let force = std::mem::take(&mut self.force_refresh);
        let leaving = self.departing.as_ref().map(|(_, at)| *at);
        self.refresh_pending = false;
        cx.spawn(async move |this, cx| {
            if after_capture {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(350))
                    .await;
                // A revision published during the settle delay will already
                // be reflected by reconciliation. Keep a manual rebuild queued.
                if this
                    .update(cx, |this, _| this.refresh_pending = this.force_refresh)
                    .is_err()
                {
                    return;
                }
            }
            let (result, warning, disabled) = cx
                .background_spawn(async move {
                    let result = gallery::listing(force);
                    let warning = result.is_ok().then(gallery::take_warning).flatten();
                    (result, warning, gallery::index_access().err())
                })
                .await;
            // Listing starts immediately. Only hold the new layout until
            // the confirmed, single-document removal has finished fading.
            if let Some(at) = leaving {
                let remaining = std::time::Duration::from_millis(90).saturating_sub(at.elapsed());
                if !remaining.is_zero() {
                    cx.background_executor().timer(remaining).await;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                let removed = this.departing.take();
                match result {
                    Ok(gallery::Listing { directory, items }) => {
                        this.last_listing = Some(Ok(()));
                        this.restore_filters(directory);
                        this.index.disabled = disabled;
                        let previous: HashMap<_, _> = this.items.iter()
                            .map(|i| (i.document_id(), i)).collect();
                        let documents: HashSet<_> = items.iter()
                            .filter(|i| previous.get(i.document_id()).is_some_and(|old| i.same_document(old)))
                            .map(Item::document_id).collect();
                        this.index.reconcile_queue(&items, &previous);
                        this.selected.retain(|id| documents.contains(id.as_str()));
                        this.tag.take_if(|(id, _)| !documents.contains(id.as_str()));
                        let keep: HashSet<_> = items.iter().map(Item::thumbnail_token).collect();
                        this.thumbs.retain(|id| keep.contains(&id), cx);
                        this.items = items;
                        this.search_ocr(cx);
                        this.filter_items(false);
                        if let Some(warning) = warning {
                            this.message = match warning {
                                gallery::Warning::Write => "有截图因写入失败、尺寸或内存上限未能记录".into(),
                                gallery::Warning::Cleanup => platform_win::tr_format!(
                                    "截图已保存，历史清理未完成。请刷新并检查目录权限或文件占用。",
                                    "Capture saved. Cleanup incomplete. Refresh and check folder permissions or files in use.",
                                    "截圖已儲存，歷史清理未完成。請重新整理並檢查目錄權限或檔案佔用。"
                                ),
                            };
                        }
                    }
                    Err(e) => {
                        this.last_listing = Some(Err(e));
                        this.index.disabled = disabled;
                        if let Some((token, _)) = removed {
                            this.forget_removed(&HashSet::from([token]), cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn apply_filter(&mut self, cx: &App) {
        self.filter_items(true);
        self.changed_from = 0;
        self.changed.start(cx);
    }

    fn filter_items(&mut self, reset: bool) {
        if reset {
            self.resume = None;
            self.position = None;
            self.loaded = PAGE;
            self.selected.clear();
            self.tag = None;
        }
        let query = &self.search;
        // Check each source once. A library can contain hundreds of items.
        let sources = Source::ALL.map(|source| {
            let label = source.label();
            (
                source,
                label.contains(query) || tr(label).to_lowercase().contains(query),
            )
        });
        self.rows = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                self.source
                    .is_none_or(|s| s == item.source || (s == Source::History && item.version > 1))
                    && self.filter.as_ref().is_none_or(|t| item.tags.contains(t))
                    && (query.is_empty()
                        || item.id().to_lowercase().contains(query)
                        || item.date.contains(query)
                        || sources
                            .iter()
                            .any(|&(source, found)| found && source == item.source)
                        || self.index.hits.contains(&item.ocr_token())
                        || item.tags.iter().any(|t| t.to_lowercase().contains(query)))
            })
            .map(|(i, _)| i)
            .collect();
        self.thumbs.pause();
        self.resume_layout(!reset);
    }
    fn shown(&self) -> &[usize] {
        &self.rows[..self.rows.len().min(self.loaded)]
    }
    fn layout(&self, keep: bool) {
        let old = self.list.logical_scroll_top();
        let n = self.shown().len().div_ceil(self.cols);
        self.list.reset(n);
        if keep && old.item_ix < n {
            self.list.scroll_to(old);
        }
    }
    fn change_tags(&mut self, index: usize, tags: Vec<String>, cx: &mut Context<Self>) {
        let item = &mut self.items[index];
        match item.set_tags(&tags) {
            Ok(()) => {
                item.tags = tags;
                self.refresh_pending |= self.loading;
                self.tag = None;
                self.message.clear();
                if self
                    .filter
                    .as_ref()
                    .is_some_and(|t| !self.items.iter().any(|v| v.tags.contains(t)))
                {
                    self.filter = None;
                }
                self.filter_items(false);
            }
            Err(e) => self.message = e.into(),
        }
        cx.notify();
    }
    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if e.is_held
            && (self.review_active() || self.viewer.opening.is_some())
            && repeated_action(&e.keystroke.key, e.keystroke.modifiers.control)
        {
            cx.stop_propagation();
            return;
        }
        if self.inspecting_text() {
            if e.keystroke.key == "escape" {
                self.leave_inspection(cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.linked.is_some() {
            if e.keystroke.key == "escape" {
                self.leave_links(w, cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.comparison.is_some() {
            self.compare_key(e, cx);
            return;
        }
        if self.cleanup.is_some() {
            if e.keystroke.key == "escape" && !self.busy {
                self.cleanup = None;
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if self.sheet.is_some() {
            if e.keystroke.key == "escape" {
                self.leave_sheet(w, cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.pdf.is_some() {
            if e.keystroke.key == "escape" {
                self.leave_pdf(cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.filters.is_open() {
            return;
        }
        let key = e.keystroke.key.as_str();
        if key == "escape" && self.viewer.opening.is_some() {
            self.close(w, cx);
            cx.stop_propagation();
            return;
        }
        if let Some(p) = self.preview.as_ref() {
            let index = p.index;
            match key {
                "escape" if p.tone.is_some() => self.exit_tone(w, cx),
                "escape" => self.close(w, cx),
                "left" if index > 0 => self.change_version(index - 1, w, cx),
                "right" if index + 1 < p.document.version_count() => {
                    self.change_version(index + 1, w, cx)
                }
                "c" if e.keystroke.modifiers.control => self.copy_preview(w, cx),
                _ => {}
            }
            cx.stop_propagation();
            return;
        }
        if let Some((id, field)) = &self.tag
            && field.focus_handle(cx).is_focused(w)
            && !field.read(cx).composing()
        {
            if key == "escape" {
                self.tag = None;
            } else if key == "enter" {
                let text = field.read(cx).query().trim().to_owned();
                if let Some(i) = self.items.iter().position(|v| v.document_id() == id) {
                    let mut tags = self.items[i].tags.clone();
                    if !text.is_empty() && !tags.contains(&text) {
                        tags.push(text);
                        self.change_tags(i, tags, cx);
                    } else {
                        self.tag = None;
                    }
                }
            } else {
                return;
            }
            if self.tag.is_none() {
                w.focus(&self.focus, cx);
            }
            cx.stop_propagation();
            cx.notify();
        }
    }
    fn close(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.clear_preview(Some(&mut *w), cx);
        self.message.clear();
        w.focus(&self.focus, cx);
        cx.notify();
    }
    fn act(
        &mut self,
        id: &str,
        token: u64,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.departing.is_some() || self.review_active() {
            return;
        }
        let Some(i) = self
            .items
            .iter()
            .position(|item| item.id() == id && item.thumbnail_token() == token)
        else {
            return;
        };
        if self.busy {
            if action == Action::Preview {
                self.viewer.queue(id, token);
            }
            return;
        }
        self.position = None;
        let item = self.items[i].clone();
        self.message.clear();
        match action {
            Action::Todo => self.todo_from_shot(&item, w),
            Action::Linked => self.inspect_links(item, false, w, cx),
            Action::InspectOcr => self.inspect_text(item, w, cx),
            Action::Ocr => {
                if self.index.can_request(&item) {
                    self.enqueue_ocr(Some(id), cx);
                }
            }
            Action::Select => {
                if !self.selected.remove(item.document_id()) {
                    self.selected.insert(item.document_id().to_owned());
                }
            }
            Action::Delete => self.remove(Removal::Items(vec![item]), w, cx),
            Action::Tag => {
                let field = input::field(cx, w, "添加标签", "添加标签，回车确认", 3, String::new());
                field.update(cx, |f, cx| {
                    f.compact = true;
                    f.focus_and_select_all(w, cx)
                });
                self.tag = Some((item.document_id().to_owned(), field));
            }
            Action::Remove(n) => {
                let mut tags = item.tags;
                if n < tags.len() {
                    tags.remove(n);
                    self.change_tags(i, tags, cx);
                }
            }
            Action::Address => {
                if let Some(path) = item.original() {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                        path.to_string_lossy().into_owned(),
                    ));
                    self.message = "已复制图片地址".into();
                } else {
                    self.message = "截图文件不存在".into();
                }
            }
            Action::Edit | Action::Copy | Action::Preview => {
                let latest = item.version_count() - 1;
                self.read_image(item, latest, action, w, cx);
            }
        }
        cx.notify();
    }

    fn todo_from_shot(&mut self, item: &Item, w: &Window) {
        let result = highlighter_host::todo::ingress::capture(item)
            .and_then(|draft| crate::todo::import::present(w, draft));
        self.message = result.err().unwrap_or_default().to_owned();
    }

    fn change_version(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.preview.as_ref() else {
            return;
        };
        if !self.busy && index != p.index && index < p.document.version_count() {
            let document = p.document.clone();
            self.release_tone(Some(w), cx);
            self.read_image(document, index, Action::Preview, w, cx);
        }
    }

    fn copy_preview(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.preview.as_ref() else {
            return;
        };
        if !self.busy {
            self.read_image(p.document.clone(), p.index, Action::Copy, w, cx);
        }
    }

    fn read_image(
        &mut self,
        document: Item,
        index: usize,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from_viewer = self.preview.is_some();
        let opening = (action == Action::Preview).then(|| self.viewer.begin());
        if opening.is_some() {
            w.focus(&self.focus, cx);
        }
        let edge = viewer::overview_edge(w.viewport_size(), w.scale_factor());
        enum Loaded {
            Edit(ImagePin, bool),
            Pixels(image::RgbaImage),
        }
        let seq = unsafe { GetClipboardSequenceNumber() };
        self.busy = true;
        self.message = "正在读取图片…".into();
        cx.spawn_in(w, async move |this, cx| {
            let stop = opening.clone();
            let result = cx
                .background_spawn(async move {
                    let cancelled = || {
                        stop.as_ref()
                            .is_some_and(|s| s.load(std::sync::atomic::Ordering::Relaxed))
                    };
                    if cancelled() {
                        return Err("已取消");
                    }
                    let item = document
                        .preview_at(index)
                        .ok_or("截图版本已变更或损坏，请刷新")?;
                    if action == Action::Edit {
                        let (job, degraded) = ImagePin::prepare_edit(&item, |source| {
                            decode(source).map(|image| image.into_raw())
                        })?;
                        return Ok((document, item, Loaded::Edit(job, degraded)));
                    }
                    let image = if stop.is_none() {
                        decode(&item)?
                    } else if viewer::oversized(item.width, item.height) {
                        item.preview_overview(edge, cancelled)
                            .and_then(|(w, h, data)| image::RgbaImage::from_raw(w, h, data))
                            .ok_or("图片解码失败")?
                    } else if let Some(data) = item.preview_native(cancelled)? {
                        image::RgbaImage::from_raw(item.width, item.height, data)
                            .ok_or("图片解码失败")?
                    } else {
                        decode_compat(&item, cancelled)?
                    };
                    Ok::<_, &'static str>((document, item, Loaded::Pixels(image)))
                })
                .await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.busy = false;
                let queued = this.viewer.finish_open();
                if (from_viewer && this.preview.is_none())
                    || opening.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
                {
                    // Escape while decoding must not reopen the viewer or
                    // finish a clipboard action from a dismissed dialog.
                    this.message.clear();
                    if let Some((id, token)) = queued
                        && w.is_visible()
                        && w.is_window_active()
                    {
                        this.act(&id, token, Action::Preview, w, cx);
                    }
                    cx.notify();
                    return;
                }
                this.message = match result {
                    Err(e) => {
                        this.release_tone(Some(w), cx);
                        e.into()
                    }
                    Ok(_) if !w.is_window_active() => "窗口已切换，已取消".into(),
                    Ok((_, _, Loaded::Edit(job, degraded))) => {
                        let Some(hwnd) = handle(w) else { return };
                        if !job.send(hwnd) {
                            "无法打开编辑器，请刷新历史或先完成当前截图".into()
                        } else if degraded {
                            "无法还原标注，已打开合成图".into()
                        } else {
                            "已打开编辑器".into()
                        }
                    }
                    Ok((document, item, Loaded::Pixels(image))) => {
                        let Some(hwnd) = handle(w) else { return };
                        if action == Action::Copy {
                            match gallery::copy_bgra(
                                hwnd as isize,
                                seq,
                                item.width,
                                item.height,
                                image.as_raw(),
                            ) {
                                Ok(()) => "已复制图片".into(),
                                Err(e) => e.into(),
                            }
                        } else {
                            // Keep the previous version visible until the next one is ready.
                            let (width, height) = image.dimensions();
                            this.clear_preview(Some(&mut *w), cx);
                            this.preview = Some(Preview {
                                document,
                                index,
                                item,
                                width,
                                height,
                                image: tile(image),
                                tone: None,
                                zoom: false,
                                scroll: Default::default(),
                                scroll_dpi: std::cell::Cell::new(w.scale_factor()),
                            });
                            w.focus(&this.focus, cx);
                            String::new()
                        }
                    }
                };
                this.load_region(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn picked(&self) -> Vec<Item> {
        self.items
            .iter()
            .filter(|v| self.selected.contains(v.document_id()))
            .cloned()
            .collect()
    }
    // A following catalog refresh can fail. Forget confirmed deletions
    // independently so those tiles cannot be displayed or requested again.
    fn forget_removed(&mut self, removed: &HashSet<u64>, cx: &mut Context<Self>) {
        self.thumbs.retain(|token| !removed.contains(&token), cx);
        self.items.retain(|item| {
            if !removed.contains(&item.thumbnail_token()) {
                return true;
            }
            self.selected.remove(item.document_id());
            self.tag.take_if(|(id, _)| id.as_str() == item.document_id());
            false
        });
        self.filter_items(false);
    }
    fn export(&mut self, cx: &mut Context<Self>) {
        let items = self.picked();
        if self.busy || self.review_active() || items.is_empty() {
            return;
        }
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr("选择导出目录").into()),
        });
        self.busy = true;
        cx.spawn(async move |this, cx| {
            let folder = picker
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .and_then(|mut p| p.pop());
            let result = if let Some(folder) = folder {
                cx.background_spawn(async move {
                    let mut count = 0;
                    for item in &items {
                        let dest = folder.join(format!("{}.png", item.id()));
                        let Ok(mut file) = std::fs::File::create_new(&dest) else {
                            continue;
                        };
                        if item
                            .export_png(&mut file)
                            .and_then(|_| file.sync_all())
                            .is_ok()
                        {
                            count += 1
                        } else {
                            drop(file);
                            let _ = std::fs::remove_file(dest);
                        }
                    }
                    platform_win::tr_format!(
                        "已导出 {count} / {} 张，重名文件保留",
                        "Exported {count} / {} images. Existing files kept.",
                        "已匯出 {count} / {} 張，同名檔案保留",
                        items.len()
                    )
                })
                .await
            } else {
                String::new()
            };
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.message = result;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[test]
fn a_second_click_or_an_old_review_cannot_accept_the_next_screen() {
    let first = Arc::new(());
    let newer = Arc::new(());
    assert!(current_click(0, &first, &first));
    assert!(current_click(1, &first, &first.clone()));
    assert!(!current_click(2, &first, &first));
    assert!(!current_click(1, &first, &newer));
    assert!(!current_click(0, &first, &newer));
    let initial = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let refreshed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    assert!(!current_click(1, &initial, &refreshed));
}

#[test]
fn holding_escape_cannot_close_both_color_mode_and_its_underlying_preview() {
    assert!(repeated_action("escape", false));
    assert!(repeated_action("enter", false));
    assert!(repeated_action("c", true));
    assert!(!repeated_action("c", false));
    assert!(!repeated_action("space", false));
}
