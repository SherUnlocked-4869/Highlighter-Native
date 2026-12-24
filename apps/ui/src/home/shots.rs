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
mod index;
mod peek;
mod thumbnails;
mod view;
mod viewer;
pub(super) use bookmark::Bookmark;
const PAGE: usize = 40;
type Tile = Arc<RenderImage>;
type Field = Entity<input::TextInput>;
enum Removal {
    Items(Vec<Item>),
    History,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Preview,
    Copy,
    Address,
    Edit,
    Select,
    Delete,
    Tag,
    Remove(usize),
    Ocr,
}
struct Preview {
    document: Item,
    index: usize,
    item: Item,
    image: Tile,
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
    refresh_pending: bool,
    force_refresh: bool,
    index: index::State,
    busy: bool,
    focus: FocusHandle,
    target: Option<search::Highlight>,
    preview: Option<Preview>,
    viewer: viewer::Viewer,
    trail: motion::Trail,
    message: String,
}
fn tile(data: image::RgbaImage) -> Tile {
    Arc::new(RenderImage::new([image::Frame::new(data)]))
}
fn decode(item: &Item) -> Result<image::RgbaImage, &'static str> {
    use image::ImageDecoder;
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
    let mut image = image::DynamicImage::from_decoder(decoder)
        .map_err(|_| "图片解码失败")?
        .into_rgba8();
    // The capture history editor and CF_DIB expect opaque top-down BGRA.
    for p in image.pixels_mut() {
        let a = p[3] as u32;
        p.0.swap(0, 2);
        if a != 255 {
            for c in &mut p.0[..3] {
                *c = (255 - (255 - u32::from(*c)) * a / 255) as u8
            }
            p[3] = 255;
        }
    }
    Ok(image)
}

impl Gallery {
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
            }
        })
        .detach();
        cx.observe_window_visibility(w, |this, visibility, _, cx| {
            if visibility.is_visible() {
                cx.notify();
            } else {
                this.thumbs.pause();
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
        })
        .detach();
        let list = ListState::new(0, ListAlignment::Top, px(50.));
        let owner = cx.weak_entity();
        list.set_scroll_handler(move |_, _, cx| {
            // A late OCR match must never move the list after a manual scroll.
            let _ = owner.update(cx, |this, _| this.position = None);
        });
        let mut result = Self {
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
            refresh_pending: false,
            force_refresh: false,
            index: index::State::default(),
            busy: false,
            focus: cx.focus_handle(),
            target: None,
            preview: None,
            viewer: Default::default(),
            trail: Default::default(),
            message: String::new(),
        };
        result.refresh(false, cx);
        result
    }
    pub(super) fn locate(&mut self, name: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        self.filters.close();
        self.target = None;
        if name == "截图历史" { return; }
        if name == "截图标签与搜索" {
            w.focus(&self.query.focus_handle(cx), cx);
        }
        // Never focus the destructive button. A second Enter must be harmless.
        self.target = Some(search::Highlight::new(name, None, cx));
        cx.notify();
    }

    fn refresh(&mut self, after_capture: bool, cx: &mut Context<Self>) {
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
                        this.index.disabled = disabled;
                        if let Some((token, _)) = removed {
                            this.forget_removed(&HashSet::from([token]), cx);
                        }
                        this.message = e.into();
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
    fn act(&mut self, id: &str, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.departing.is_some() || self.preview.is_some() {
            return;
        }
        let Some(i) = self.items.iter().position(|item| item.id() == id) else {
            return;
        };
        self.position = None;
        let item = self.items[i].clone();
        self.message.clear();
        match action {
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

    fn change_version(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.preview.as_ref() else {
            return;
        };
        if !self.busy && index != p.index && index < p.document.version_count() {
            self.read_image(p.document.clone(), index, Action::Preview, w, cx);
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
                    let item = document
                        .preview_at(index)
                        .ok_or("截图版本已变更或损坏，请刷新")?;
                    if action == Action::Edit {
                        let (job, degraded) = ImagePin::prepare_edit(&item, |source| {
                            decode(source).map(|image| image.into_raw())
                        })?;
                        return Ok((document, item, Loaded::Edit(job, degraded)));
                    }
                    let image = if let Some(stop) = stop
                        && viewer::oversized(item.width, item.height)
                    {
                        item.preview_overview(edge, || stop.load(std::sync::atomic::Ordering::Relaxed))
                            .and_then(|(w, h, data)| image::RgbaImage::from_raw(w, h, data))
                            .ok_or("图片解码失败")?
                    } else {
                        decode(&item)?
                    };
                    Ok::<_, &'static str>((document, item, Loaded::Pixels(image)))
                })
                .await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.busy = false;
                this.viewer.opening = None;
                if (from_viewer && this.preview.is_none())
                    || opening.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
                {
                    // Escape while decoding must not reopen the viewer or
                    // finish a clipboard action from a dismissed dialog.
                    cx.notify();
                    return;
                }
                this.message = match result {
                    Err(e) => e.into(),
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
    fn remove(&mut self, scope: Removal, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.loading {
            return;
        }
        // Freeze the exact documents counted in the prompt. Do not re-list
        // after confirmation or apply a filter to the full-history action.
        let (items, clear_history) = match scope {
            Removal::History => (self.items.clone(), true),
            Removal::Items(items) => (items, false),
        };
        if items.is_empty() { return; }
        let total = items.len();
        let single = (!clear_history && total == 1).then(|| items[0].thumbnail_token());
        let question = if clear_history {
            platform_win::tr_format!(
                "确定清空全部 {} 条截图历史？包括筛选和分页未显示的记录。",
                "Clear all {} captures, including those hidden by filters or pagination?",
                "確定清空全部 {} 筆截圖歷史？包括篩選和分頁未顯示的記錄。",
                items.len()
            )
        } else {
            platform_win::tr_format!(
                "确定删除 {} 条截图历史？",
                "Delete {} captures?",
                "確定刪除 {} 筆截圖歷史？",
                items.len()
            )
        };
        self.thumbs.pause();
        let answer = w.prompt(
            gpui::PromptLevel::Warning,
            &question,
            Some(tr(
                "原图、所有版本、文字索引和标签将被删除。手动保存的文件会保留。",
            )),
            &[tr("删除"), tr("取消")],
            cx,
        );
        self.busy = true;
        cx.spawn(async move |this, cx| {
            let yes = matches!(answer.await, Ok(0));
            let removed = if yes && this.upgrade().is_some() {
                cx.background_spawn(async move {
                    items.iter()
                        .filter(|i| i.remove())
                        .map(Item::thumbnail_token)
                        .collect::<HashSet<_>>()
                })
                .await
            } else {
                HashSet::new()
            };
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                if yes {
                    let failed = total - removed.len();
                    this.message = if failed == 0 {
                        if !cx.reduce_motion() && let Some(token) = single
                            && this.shown().iter().any(|&i| this.items[i].thumbnail_token() == token)
                        {
                            this.departing = Some((token, std::time::Instant::now()));
                        }
                        "已删除".into()
                    } else {
                        platform_win::tr_format!(
                            "{failed} 条未能删除",
                            "Failed to delete {failed}",
                            "{failed} 筆未能刪除"
                        )
                    };
                    // A single fading card keeps its existing tile until the
                    // layout switches. It cannot start another thumbnail read.
                    if this.departing.is_none() && !removed.is_empty() {
                        this.forget_removed(&removed, cx);
                    }
                    this.refresh(false, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn export_pdf(&mut self, w: &Window, cx: &mut Context<Self>) {
        if self.busy || self.departing.is_some() || self.selected.is_empty() {
            return;
        }
        let Some(owner) = handle(w).map(|hwnd| hwnd as isize) else {
            return;
        };
        let items = self.picked();
        let total = items.len();
        self.busy = true;
        self.message = "正在导出 PDF…".into();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { gallery::export_pdf(owner, items) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.message = match result {
                    Ok(None) => String::new(),
                    Ok(Some(n)) if n == total => platform_win::tr_format!(
                        "已导出 {n} 页 PDF",
                        "PDF pages exported · {n}",
                        "已匯出 {n} 頁 PDF"
                    ),
                    Ok(Some(n)) => {
                        let cap = if total > 50 {
                            tr("，单次最多 50 页")
                        } else {
                            ""
                        };
                        platform_win::tr_format!(
                            "已导出 {n} 页 PDF，{} 项未导出{cap}",
                            "PDF pages exported · {n}. Skipped {}{cap}",
                            "已匯出 {n} 頁 PDF，{} 項未匯出{cap}",
                            total.saturating_sub(n)
                        )
                    }
                    Err(error) => error.into(),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn export(&mut self, cx: &mut Context<Self>) {
        let items = self.picked();
        if self.busy || items.is_empty() {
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
