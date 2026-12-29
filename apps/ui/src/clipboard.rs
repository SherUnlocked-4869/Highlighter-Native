//! An independent opt-in session. No listener exists at startup.
mod capacity;
mod chrome;
mod cleanup;
#[cfg(feature = "input-probe")]
mod controlled;
#[cfg(all(test, todo_view_tests))]
mod fixture;
mod formats;
// A pure encoder only. Local search never starts the history listener.
pub(crate) fn encode_file_list(files: &[String]) -> Result<Vec<u8>, &'static str> {
    formats::write_files(files)
}
mod filters;
mod grid;
mod history;
mod images;
mod inbox;
#[cfg(feature = "input-probe")]
mod media_probe;
mod merge;
mod native;
pub(crate) use capacity::{Capacity, REASONS, read as read_capacity};
pub(crate) use native::{ReplyWindow, request_clear};
mod navigation;
mod ocr;
pub(crate) mod outgoing;
#[cfg(feature = "input-probe")]
mod overlap;
mod paste;
mod placement;
mod preview;
#[cfg(feature = "input-probe")]
mod probe;
mod search;
mod sheet;
mod task_transfer;
mod updates;
use super::*;
use crate::palette::Palette;
use crate::panel_chrome::{Hint, button};
#[cfg(all(test, todo_view_tests))]
use fixture as panel_io;
use formats::Content;
use gpui::{Div, EntityInputHandler, KeyDownEvent, Modifiers, MouseButton, Stateful, Task};
use highlighter_host::home as prefs;
use history::{Category, History, Item};
#[cfg(not(all(test, todo_view_tests)))]
use native as panel_io;
use navigation::{Navigation, Stop};
use platform_win::{
    locale::{self, panel_label as tr},
    tr_format,
};
use std::cell::Cell;
use std::sync::Arc;
use updates::{Change, ReadOrigin};

actions!(clips, [Older, Newer]);
const PREVIEW_EDGE: u32 = 768;

fn panel_policy() -> Result<prefs::ClipboardPolicy, &'static str> {
    #[cfg(all(test, todo_view_tests))]
    {
        Ok(fixture::policy())
    }
    #[cfg(not(all(test, todo_view_tests)))]
    prefs::ClipboardPolicy::load()
}

fn bind_panel(cx: &mut App) {
    input::bind(cx);
    cx.bind_keys([
        KeyBinding::new("down", Older, Some("ClipboardPanel")),
        KeyBinding::new("up", Newer, Some("ClipboardPanel")),
    ]);
}

struct Recording {
    _listener: native::Listener,
    _events: Task<()>,
    queue: async_channel::Sender<u32>,
    reading: Option<u32>,
    busy: Option<native::ReadRequest>,
    refresh: Option<(u32, u64)>,
}

impl Recording {
    // Refresh can join an in-flight capture or retry the exact notification
    // lost to contention. It must never sample unrelated or pre-opt-in data.
    fn refresh(&mut self, intent: u64) -> bool {
        let seq = native::sequence();
        if self.reading != Some(seq) {
            let Some(request) = self.busy.as_ref() else {
                return false;
            };
            if request.sequence != seq || !request.active() {
                self.busy = None;
                return false;
            }
            // Never displace a newer notification in the one-slot queue.
            if self.queue.try_send(seq).is_err() && self.refresh.map(|r| r.0) != Some(seq) {
                return false;
            }
        }
        self.refresh = Some((seq, intent));
        true
    }

    fn begin(
        &mut self,
        seq: u32,
        requests: &impl Fn(u32) -> native::ReadRequest,
    ) -> native::ReadRequest {
        self.reading = Some(seq);
        self.busy
            .take()
            .filter(|request| request.sequence == seq)
            .unwrap_or_else(|| requests(seq))
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum CopyMode {
    Standard,
    SkipHistory,
    Minimize,
    Selection,
    Moment(bool),
}
impl CopyMode {
    fn with_shift(shift: bool) -> Self {
        if shift {
            Self::SkipHistory
        } else {
            Self::Standard
        }
    }

    fn should_minimize(
        self,
        published: Result<(), &'static str>,
        still_current: impl FnOnce() -> bool,
    ) -> bool {
        self == Self::Minimize && published.is_ok() && still_current()
    }
}
struct CopyIntent {
    action: CopyAction,
    mode: CopyMode,
    focus: FocusHandle,
    target: panel_io::CopyTarget,
    origin: Option<platform_win::paste::Destination>,
}
// GPUI carries pending mouse-down state across frames by element ID. Bind
// footer controls to the whole interaction, including an A -> B -> A change.
#[derive(Clone, Copy, PartialEq, Eq)]
struct RowAction {
    id: usize,
    revision: u64,
}

// A recognition result is bound to a particular preview, even if the user
// returns to the same row. It must never fall back to copying the image.
#[derive(Clone, Copy, PartialEq, Eq)]
struct CopyAction {
    row: RowAction,
    recognized: Option<preview::Request>,
}
impl CopyAction {
    fn valid(
        self,
        selected: Option<usize>,
        intent: u64,
        preview: Option<preview::Request>,
    ) -> bool {
        self.row.valid(selected, intent)
            && self
                .recognized
                .is_none_or(|source| source.id == self.row.id && Some(source) == preview)
    }
    fn content(self, item: &Item, text: Option<&str>) -> Option<Content> {
        if self.row.id != item.id {
            return None;
        }
        match self.recognized {
            None => Some(item.content.clone()),
            Some(source) if source.id == item.id && item.content.image() => {
                Some(Content::Text(text?.to_owned()))
            }
            _ => None,
        }
    }
}
impl RowAction {
    fn key(self, name: &'static str) -> gpui::ElementId {
        (name, self.revision).into()
    }
    fn valid(self, selected: Option<usize>, revision: u64) -> bool {
        selected == Some(self.id) && self.revision == revision
    }
}
struct Panel {
    window: gpui::AnyWindowHandle,
    session: bool,
    parked: bool,
    release_task: Option<Task<()>>,
    presentation: u64,
    paste_feedback: Option<Task<()>>,
    search: Entity<input::TextInput>,
    nav: Navigation,
    query: String,
    scan: search::Scan,
    category: Category,
    scope: filters::Scope,
    scope_picker: crate::home::Picker,
    pinned_only: bool,
    merge: Option<merge::Mode>,
    counts: [usize; Category::TABS.len()],
    history: History,
    archive: Option<(history::archive::Writer, Task<()>)>,
    opening_archive: Option<crate::motion::Waiting>,
    archive_unavailable: bool,
    repairing: bool,
    rows: Rc<Vec<usize>>,
    changed: crate::motion::Pulse,
    changed_id: Option<usize>,
    list: ListState,
    grid: grid::Grid,
    limit: usize,
    more: bool,
    selected: Option<usize>,
    recent: Option<usize>,
    status: &'static str,
    table_notice: Option<String>,
    recording: Option<Recording>,
    _inbox: Option<Task<()>>,
    reading: bool,
    media: bool,
    options: u32,
    config: Option<(native::Options, Task<()>)>,
    publishing: bool,
    intent: u64,
    pending_copy: Option<CopyIntent>,
    pending_task: Option<Task<()>>,
    confirming: bool,
    cleanup: cleanup::State,
    managing: bool,
    preview: bool,
    sheet: sheet::Sheet,
    detail_scroll: Option<(usize, gpui::Pixels)>,
    menu: Option<images::Menu>,
    menu_trail: crate::motion::Trail,
    image_busy: bool,
    table_ocr: Option<images::TableOcr>,
    tile_jobs: grid::TileJobs,
    file_dialog: bool,
    large: Option<Arc<gpui::RenderImage>>,
    scaling: preview::PreviewWork,
    recognition: preview::PreviewWork,
    extracted: Option<Arc<str>>,
    ocr_note: Option<&'static str>,
    preview_revision: u64,
    #[cfg(feature = "input-probe")]
    on_ocr: Option<async_channel::Sender<media_probe::Request>>,
    read_access: native::ReadAccess,
}

pub(super) fn launch() {
    #[cfg(feature = "input-probe")]
    let isolated = if isolated_mode() {
        if platform_win::secondary().is_none() {
            eprintln!("private EDIT requires a secondary display");
            std::process::exit(3);
        }
        Some(
            highlighter_host::IsolatedEdit::prepare().unwrap_or_else(|err| {
                eprintln!("private EDIT unavailable: {err}");
                std::process::exit(3);
            }),
        )
    } else {
        None
    };
    crate::window_frame::run(move |cx: &mut App| {
        let probe =
            cfg!(feature = "input-probe") && std::env::args_os().any(|a| a == "--clipboard-probe");
        let media_probe = isolated_mode()
            || (cfg!(feature = "input-probe")
                && std::env::args_os().any(|a| a == "--clipboard-media-probe"));
        let session = !probe && !media_probe && std::env::args_os().any(|a| a == "--session-pipe");
        let passive = session && std::env::args_os().any(|a| a == "--session-passive");
        #[cfg(feature = "input-probe")]
        let overlap_enabled = passive
            && ["--secondary", "--clipboard", "--overlap-panel"]
                .into_iter()
                .all(|flag| std::env::args_os().any(|arg| arg == flag));
        let primary = cx.primary_display().map(|d| d.id());
        let display = if probe || media_probe || std::env::args_os().any(|a| a == "--secondary") {
            cx.displays()
                .into_iter()
                .find(|d| primary.is_some() && Some(d.id()) != primary)
        } else {
            home::display(cx)
        };
        let Some(display) = display else {
            if isolated_mode() {
                std::process::exit(3);
            }
            cx.quit();
            return;
        };
        bind_panel(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let display_id = Some(display.id());
        let (bounds, minimum) = placement::opening(display.visible_bounds());
        let opening = cx.open_window(
            WindowOptions {
                display_id,
                focus: !probe && !media_probe && !passive,
                show: !passive,
                window_min_size: Some(minimum),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: window_frame::custom_titlebar("Highlighter · 剪贴板"),
                ..Default::default()
            },
            move |w, cx| {
                cx.new(|cx| {
                    // The host locates this window by its stable native title.
                    crate::window_frame::install(w, cx, None);
                    if !probe && !media_probe {
                        crate::window_frame::on_resized(w, placement::remember);
                    }
                    let mut panel = Panel::new(w, cx);
                    panel.session = passive;
                    panel.parked = passive;
                    if session {
                        let persistent = passive && !cfg!(feature = "input-probe");
                        match inbox::start(cx, persistent) {
                            Ok(task) => {
                                panel.opening_archive = persistent.then(Default::default);
                                panel._inbox = Some(task);
                            }
                            Err(_) => panel.status = "无法启动托盘收录，仍可手动收录",
                        }
                    }
                    #[cfg(feature = "input-probe")]
                    if media_probe {
                        let view = cx.entity();
                        w.on_next_frame(move |w, cx| media_probe::start(view, w, cx, isolated));
                    } else if probe {
                        let view = cx.entity();
                        w.on_next_frame(move |w, cx| probe::step(view, w, cx, 0));
                    } else if overlap_enabled {
                        overlap::start(cx.entity(), w, cx);
                    }
                    panel
                })
            },
        );
        cx.spawn(async move |cx| {
            if opening.await.is_err() {
                if isolated_mode() {
                    std::process::exit(3);
                }
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

fn isolated_mode() -> bool {
    cfg!(feature = "input-probe")
        && std::env::args_os().any(|arg| arg == "--clipboard-isolated-edit")
}

async fn read(
    panel: &gpui::WeakEntity<Panel>,
    request: native::ReadRequest,
    options: u32,
    cx: &mut gpui::AsyncApp,
) -> Result<Item, &'static str> {
    let executor = cx.background_executor().clone();
    let mut item = cx
        .background_spawn(async move {
            let (content, source) = native::collect(&request, options, &executor).await?;
            if !request.active() {
                return Err("已取消收录");
            }
            let mut item = Item::new(content)?;
            item.source = source;
            Ok::<_, &'static str>(item)
        })
        .await?;
    item.verify_duplicate(panel, cx).await;
    Ok(item)
}

impl Panel {
    fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = input::field(
            cx,
            w,
            "搜索历史文本、文件名或路径",
            "搜索历史文本、文件名或路径",
            Stop::Search as isize + 1,
            String::new(),
        );
        search.update(cx, |input, _| {
            input.compact = true;
            input.embedded_right_padding = Some(px(11.));
        });
        let nav = Navigation::new(search.focus_handle(cx), Palette::load(w), cx);
        // Dynamic controls disappear after actions such as OCR completion,
        // removing the last row or leaving a preview. Restore a reachable stop.
        cx.on_focus_lost(w, |this, w, cx| {
            if this.parked {
                return;
            }
            this.invalidate_intent();
            let fallback = if this.selected.is_some() {
                Stop::History
            } else {
                Stop::Search
            };
            w.focus(this.nav.handle(fallback), cx);
            cx.notify();
        })
        .detach();
        w.focus(&search.focus_handle(cx), cx);
        cx.on_blur(&search.focus_handle(cx), w, |this, _, cx| {
            // Opening a tile's menu already cancels the old press and moves
            // focus to History. Its deferred search blur must not close it.
            if this.menu.is_none() && !this.cleanup.reviewing() {
                this.invalidate_intent();
            }
            cx.notify();
        })
        .detach();
        cx.observe_window_activation(w, |this, w, cx| {
            if this.file_dialog {
                return;
            }
            if !w.is_window_active() {
                if this.session {
                    this.hide(w, cx);
                } else {
                    if this.drop_merge() {
                        this.refresh(this.selected, cx);
                    }
                    this.invalidate_intent();
                }
                cx.notify();
            } else if this.session {
                this.nav.palette = Palette::load(w);
                this.presentation = this.presentation.wrapping_add(1);
                this.paste_feedback.take();
                if std::mem::take(&mut this.parked) {
                    placement::restore(w, this.presentation, cx);
                    this.release_task.take();
                    if matches!(
                        this.status,
                        paste::COPIED
                            | paste::CANCELLED
                            | paste::SENT
                            | "已复制，可在目标应用粘贴。"
                    ) {
                        this.status = if this.recording.is_some() {
                            "正在记录"
                        } else {
                            "记录已暂停"
                        };
                    }
                    // A direct lookup or screenshot can arrive before the
                    // host brings this window forward. Keep its selection.
                    if let Some(request) = this.visible_preview() {
                        if this.sheet.ocr.is_none() {
                            this.request_preview(request, cx);
                        }
                    } else {
                        this.refresh(None, cx);
                    }
                    cx.notify();
                }
                let stop = if this.preview
                    && this
                        .selected
                        .and_then(|id| this.history.get(id))
                        .is_some_and(|item| item.content.image())
                {
                    Stop::History
                } else {
                    Stop::Search
                };
                w.focus(this.nav.handle(stop), cx);
            }
        })
        .detach();
        cx.observe(&search, |this, field, cx| {
            let input = field.read(cx);
            if !input.composing() && input.query() != this.query {
                this.search_query(input.query().to_owned(), cx);
            } else if input.composing() || input.selecting() {
                // A drag or cancelled composition may end with the exact
                // previous query. Do not revive a pending button press.
                this.invalidate_intent();
                cx.notify();
            }
        })
        .detach();
        Self {
            window: w.window_handle(),
            session: false,
            parked: false,
            release_task: None,
            presentation: 0,
            paste_feedback: None,
            search,
            nav,
            query: String::new(),
            scan: search::Scan::default(),
            category: Category::All,
            scope: Default::default(),
            scope_picker: crate::home::Picker::new(w, cx),
            pinned_only: false,
            merge: None,
            counts: [0; Category::TABS.len()],
            history: History::default(),
            archive: None,
            opening_archive: None,
            archive_unavailable: false,
            repairing: false,
            rows: Rc::default(),
            changed: Default::default(),
            changed_id: None,
            list: Self::history_list(cx),
            grid: grid::Grid::new(w),
            limit: grid::PAGE,
            more: false,
            selected: None,
            recent: None,
            status: "历史记录未开启",
            table_notice: None,
            recording: None,
            _inbox: None,
            reading: false,
            media: false,
            options: prefs::TEXT,
            config: None,
            intent: 0,
            publishing: false,
            pending_copy: None,
            pending_task: None,
            confirming: false,
            cleanup: cleanup::State::default(),
            managing: false,
            preview: false,
            sheet: sheet::Sheet::default(),
            detail_scroll: None,
            menu: None,
            menu_trail: Default::default(),
            image_busy: false,
            table_ocr: None,
            tile_jobs: grid::TileJobs::default(),
            file_dialog: false,
            large: None,
            scaling: preview::PreviewWork::default(),
            recognition: preview::PreviewWork::default(),
            extracted: None,
            ocr_note: None,
            preview_revision: 0,
            #[cfg(feature = "input-probe")]
            on_ocr: None,
            read_access: native::ReadAccess::default(),
        }
    }
    fn cancel_clear(&mut self) {
        self.cleanup.invalidate();
        self.confirming = false;
    }
    fn invalidate_intent(&mut self) {
        self.cancel_clear();
        // Both table entry points require the original selection and focus
        // to remain current until the save dialog takes over.
        self.table_ocr.take();
        // A tile action is valid only for this intent. An open preview has
        // its own revision and can survive unrelated clipboard arrivals.
        if !self.preview {
            self.recognition.changed();
        }
        self.menu = None;
        self.table_notice = None;
        self.intent += 1;
        self.pending_copy = None;
        self.pending_task = None;
    }
    fn sync_preview(&mut self, cx: &mut Context<Self>) {
        self.table_ocr.take();
        self.preview_revision += 1;
        self.sheet = sheet::Sheet::default();
        self.sheet.initial_status = self.status;
        self.nav.scroll = gpui::ScrollHandle::new();
        self.scaling.changed();
        self.recognition.changed();
        self.extracted = None;
        self.ocr_note = None;
        if let Some(large) = self.large.take() {
            cx.drop_image(large, None);
        }
        if let Some(request) = self.visible_preview() {
            self.request_preview(request, cx);
        }
    }
    fn refresh(&mut self, prefer: Option<usize>, cx: &mut Context<Self>) {
        self.rebuild(Change::Select(prefer), cx)
    }
    fn search_ready(&self, cx: &App) -> bool {
        let search = self.search.read(cx);
        !search.composing() && !search.selecting() && search.query() == self.query
    }
    fn search_query(&mut self, query: String, cx: &mut Context<Self>) {
        let open = self.detail_id().is_some();
        if (open || self.detail_scroll.is_some())
            && self.query.trim().to_lowercase() != query.trim().to_lowercase()
        {
            // A retained row needs a new match location, including when its
            // original lives in this session and no archive scan is required.
            self.detail_scroll = None;
            if open {
                self.sync_preview(cx);
            }
        }
        self.query = query;
        self.rebuild(Change::Filter, cx);
    }
    fn show_lookup(&mut self, text: String, cx: &mut Context<Self>) -> bool {
        if self.merge.is_some()
            || !platform_win::session::valid_lookup(&text)
            || !self.search_ready(cx)
            || self.confirming
            || self.reading
            || self.recording.as_ref().is_some_and(|r| r.reading.is_some())
            || self.publishing
            || self.pending_copy.is_some()
            || self.recognition.busy()
            || self.scaling.busy()
        {
            return false;
        }
        // A pipe request has no borrowed window. Use only this panel's handle
        // to replace the complete field and notify native text services.
        let end = self.query.encode_utf16().count();
        if self
            .window
            .update(cx, |_, w, cx| {
                self.search.update(cx, |field, cx| {
                    field.replace_text_in_range(Some(0..end), &text, w, cx)
                });
            })
            .is_err()
        {
            return false;
        }
        self.category = Category::All;
        self.scope_picker.close();
        self.scope = Default::default();
        self.pinned_only = false;
        self.status = "已查找会话历史，未收录划词";
        self.search_query(text, cx);
        true
    }
    fn select_category(&mut self, category: Category, cx: &mut Context<Self>) {
        if self.merge.is_some() || !self.search_ready(cx) {
            return;
        }
        self.category = category;
        self.rebuild(Change::Filter, cx);
    }
    fn focus_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.search_ready(cx) {
            self.invalidate_intent();
            self.search
                .update(cx, |field, cx| field.focus_and_select_all(w, cx));
            cx.notify();
        }
    }
    fn apply(
        &mut self,
        origin: ReadOrigin,
        seq: u32,
        result: Result<Item, &'static str>,
        cx: &mut Context<Self>,
    ) {
        self.cancel_clear();
        if native::sequence() != seq {
            self.status = "内容已更新，跳过旧请求";
        } else {
            let background = origin.background(self.intent, self.preview);
            if self.session && self.history.expire() {
                self.refresh(self.selected, cx);
            }
            let keep = self.selected.filter(|_| background);
            let before = self.history.len();
            match result.and_then(|item| {
                let source = item.source.clone();
                self.history
                    .insert_preserving(item, keep)
                    .map(|id| (id, source))
            }) {
                Ok((id, source)) => {
                    if origin.automatic() {
                        self.history.recorded(id, source, self.archive.is_some());
                    }
                    let interrupted = self.publishing || self.pending_copy.is_some();
                    let notified = self.session && origin.automatic();
                    let change = if background {
                        Change::Background(id)
                    } else {
                        Change::Select(Some(id))
                    };
                    if matches!(origin, ReadOrigin::Refresh) {
                        self.refresh(None, cx);
                    } else if notified {
                        self.arrival(id, before, cx);
                    } else {
                        self.rebuild(change, cx);
                    }
                    self.status = if interrupted {
                        "已收录新内容，旧复制已取消"
                    } else if notified {
                        "正在记录"
                    } else if self.rows.contains(&id) {
                        "已收录"
                    } else {
                        "已收录，当前筛选未显示"
                    };
                }
                Err(reason) => {
                    if origin.automatic() {
                        capacity::skipped(reason);
                    }
                    self.status = reason;
                }
            }
        }
        cx.notify();
    }
    fn finish_notification(
        &mut self,
        request: native::ReadRequest,
        result: Result<Item, &'static str>,
        cx: &mut Context<Self>,
    ) {
        let Some(recording) = self.recording.as_mut() else {
            return;
        };
        let seq = request.sequence;
        recording.reading = None;
        let refresh = recording.refresh.take();
        if !request.active() || seq != native::sequence() {
            if refresh.is_some() && self.status == "正在读取剪贴板…" {
                self.status = "内容已更新，跳过旧请求";
                cx.notify();
            }
            return;
        }
        if matches!(result, Err(native::BUSY)) {
            // No payload or open handle survives the failed attempt.
            recording.busy = Some(request);
        }
        // A late response must not reset a newer search, scroll or selection.
        let origin = if refresh == Some((seq, self.intent)) && !self.parked {
            ReadOrigin::Refresh
        } else {
            ReadOrigin::Listener
        };
        self.apply(origin, seq, result, cx);
    }

    fn collect(&mut self, cx: &mut Context<Self>) {
        if isolated_mode() || self.reading || !self.search_ready(cx) {
            return;
        }
        if self.recording.is_some() {
            self.status = "记录中，请先停止记录再手动收录";
            cx.notify();
            return;
        }
        if self.session {
            match prefs::ClipboardPolicy::load() {
                Ok(policy) => {
                    self.read_access = native::ReadAccess::with_exclusions(policy.excluded)
                }
                Err(reason) => {
                    self.status = reason;
                    cx.notify();
                    return;
                }
            }
        }
        self.invalidate_intent();
        self.reading = true;
        let formats = self.options & prefs::FORMATS;
        let seq = native::sequence();
        let requests = self.read_access.requests();
        let request = requests(seq);
        let origin = ReadOrigin::Manual(self.intent);
        self.status = "正在读取剪贴板…";
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = read(&this, request.clone(), formats, cx).await;
            let _ = this.update(cx, |this, cx| {
                if request.active() {
                    this.reading = false;
                    this.apply(origin, seq, result, cx);
                }
            });
        })
        .detach();
    }
    fn stop_reads(&mut self) {
        self.read_access = native::ReadAccess::default();
        self.recording.take();
        self.reading = false;
    }
    fn toggle_media(&mut self, cx: &mut Context<Self>) {
        if self.opening_archive.is_some() {
            return;
        }
        if self.session {
            let mut options = prefs::clipboard_options();
            if self.media {
                options &= !(prefs::IMAGES | prefs::FILES);
            } else {
                options |= prefs::IMAGES | prefs::FILES;
            }
            if prefs::set_clipboard_options(options) {
                self.apply_options(options, cx);
            }
            return;
        }
        if self.search.read(cx).composing() {
            return;
        }
        self.invalidate_intent();
        self.stop_reads();
        self.media = !self.media;
        self.options = if self.media {
            prefs::FORMATS
        } else {
            prefs::TEXT
        };
        self.status = if self.media {
            "已启用图片和文件列表，记录已关闭"
        } else {
            "只收文字，记录已关闭"
        };
        cx.notify();
    }
    fn watch_options(&mut self, cx: &mut Context<Self>) {
        if self.config.is_some() || isolated_mode() {
            return;
        }
        let (tx, rx) = async_channel::bounded(1);
        match native::options(tx) {
            Ok(owner) => {
                let changes = cx.spawn(async move |this, cx| {
                    while let Ok(event) = rx.recv().await {
                        if this
                            .update(cx, |this, cx| match event {
                                native::ConfigEvent::Reload => {
                                    this.apply_options(prefs::clipboard_options(), cx)
                                }
                                native::ConfigEvent::Ask(request) => {
                                    this.confirm_clear(request, cx)
                                }
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                });
                self.config = Some((owner, changes));
                self.apply_options(prefs::clipboard_options(), cx);
            }
            Err(reason) => {
                self.status = reason;
                cx.notify();
            }
        }
    }
    fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.opening_archive.is_some() || isolated_mode() || self.search.read(cx).composing() {
            return;
        }
        let mut options = if self.session {
            prefs::clipboard_options()
        } else {
            self.options
        };
        if self.recording.is_some() {
            options |= prefs::PAUSED;
        } else {
            options = (options | prefs::ENABLED) & !prefs::PAUSED;
            if options & prefs::FORMATS == 0 {
                self.status = "请先在设置中选择记录类型";
                cx.notify();
                return;
            }
        }
        if self.session && !prefs::set_clipboard_options(options) {
            self.status = "无法保存剪贴板设置";
            cx.notify();
            return;
        }
        self.apply_options(options, cx);
    }
    fn apply_options(&mut self, mut options: u32, cx: &mut Context<Self>) {
        self.paste_feedback.take();
        if self.drop_merge() {
            self.refresh(self.selected, cx);
        }
        self.invalidate_intent();
        self.stop_reads();
        if self.session {
            let policy = match prefs::ClipboardPolicy::load() {
                Ok(policy) => policy,
                Err(reason) => {
                    self.options = 0;
                    self.media = false;
                    capacity::publish(self);
                    self.status = reason;
                    cx.notify();
                    return;
                }
            };
            options = policy.options;
            self.read_access = native::ReadAccess::with_exclusions(policy.excluded);
            let old = self.history.storage;
            self.history.storage = policy.storage;
            if old.thumbnails_mib != policy.storage.thumbnails_mib {
                self.history.release_thumbnails();
                self.history.trim_grid(&self.rows);
                for image in self.history.retired.drain(..) {
                    cx.drop_image(image, None);
                }
            }
            if self.parked && old.release_ms != policy.storage.release_ms {
                self.schedule_release(cx);
            }
            if self.history.apply_limits(policy.limits) {
                self.refresh(self.selected, cx);
            } else if old.thumbnails_mib != policy.storage.thumbnails_mib
                && let Some((writer, _)) = &mut self.archive
            {
                writer.queue(&self.history);
            }
        }
        self.options = options;
        self.media = options & (prefs::IMAGES | prefs::FILES) != 0;
        if !prefs::listening(options) {
            self.status = if options & prefs::ENABLED == 0 {
                "历史记录未开启"
            } else {
                "记录已暂停"
            };
        } else {
            let (tx, rx) = async_channel::bounded(1);
            match native::listen(tx.clone()) {
                Err(e) => self.status = e,
                Ok(listener) => {
                    let requests = self.read_access.requests();
                    let formats = self.options & prefs::FORMATS;
                    let events = cx.spawn(async move |this, cx| {
                        while let Ok(seq) = rx.recv().await {
                            let Ok(Some(request)) = this.update(cx, |this, _| {
                                this.recording.as_mut().map(|r| r.begin(seq, &requests))
                            }) else {
                                break;
                            };
                            let result = if request.active() {
                                read(&this, request.clone(), formats, cx).await
                            } else {
                                Err("已取消收录")
                            };
                            if this
                                .update(cx, |this, cx| {
                                    this.finish_notification(request, result, cx);
                                })
                                .is_err()
                            {
                                break;
                            }
                        }
                    });
                    self.recording = Some(Recording {
                        _listener: listener,
                        _events: events,
                        queue: tx,
                        reading: None,
                        busy: None,
                        refresh: None,
                    });
                    self.status = "正在记录";
                }
            }
        }
        if self.session {
            capacity::publish(self);
        }
        cx.notify();
    }
    // GPUI dispatches key bindings before capture, without the key repeat flag.
    // Keep only repeatable navigation bound and handle one-shot shortcuts here.
    fn shortcut(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.scope_picker.is_open() || event.prefer_character_input || self.search.read(cx).composing() {
            return;
        }
        if self.merge.is_some() {
            self.merge_key(event, w, cx);
            return;
        }
        if self.cleanup_key(event, w, cx) {
            return;
        }
        if self.menu_key(event, w, cx)
            || self.sheet_key(event, w, cx)
            || self.navigate(event, w, cx)
        {
            return;
        }
        let modifiers = event.keystroke.modifiers;
        if modifiers == Modifiers::control()
            && let Some(category) = Category::shortcut(event.keystroke.key.as_str())
        {
            cx.stop_propagation();
            if !event.is_held {
                self.select_category(category, cx);
            }
            return;
        }
        let key = event.keystroke.key.as_str();
        let copy = match key {
            "t" if modifiers == Modifiers::control() || modifiers == Modifiers::control_shift() => {
                Some((true, CopyMode::with_shift(modifiers.shift)))
            }
            "c" if modifiers == Modifiers::control_shift() => Some((false, CopyMode::SkipHistory)),
            "enter" if modifiers == Modifiers::control() => Some((false, CopyMode::Minimize)),
            _ => None,
        };
        if let Some((text, mode)) = copy {
            cx.stop_propagation();
            if !event.is_held
                && let Some(action) = self.copy_action(text)
            {
                self.copy_now(action, mode, w, cx);
            }
            return;
        }
        let action: fn(&mut Self, &mut Window, &mut Context<Self>) = match key {
            "m" if modifiers == Modifiers::control() => Self::begin_merge,
            "f" if modifiers == Modifiers::control() => Self::focus_search,
            "j" if modifiers == Modifiers::control() => Self::jump_to_recent,
            "escape" if !modifiers.modified() => |this, w, cx| {
                if this.preview {
                    this.toggle_preview(cx);
                } else {
                    this.hide(w, cx);
                }
            },
            "delete" if modifiers == Modifiers::control() => |this, _, cx| this.remove(cx),
            "delete" if modifiers == Modifiers::control_shift() => |this, _, cx| this.clear(cx),
            "d" if modifiers == Modifiers::control() => |this, _, cx| this.pin(cx),
            "p" if modifiers == Modifiers::control() => |this, w, cx| {
                this.toggle_preview(cx);
                w.focus(this.nav.handle(Stop::History), cx);
            },
            "i" if modifiers == Modifiers::control() => |this, _, cx| this.collect(cx),
            "m" if modifiers == Modifiers::control_shift() => |this, _, cx| this.toggle_media(cx),
            "h" if modifiers == Modifiers::control_shift() => |this, _, cx| this.toggle(cx),
            _ => return,
        };
        cx.stop_propagation();
        if !event.is_held {
            action(self, w, cx);
        }
    }
    fn move_by(&mut self, step: isize, cx: &mut Context<Self>) {
        if self.search.read(cx).composing() || self.rows.is_empty() {
            return;
        }
        let last = self.rows.len() - 1;
        let index = match self.rows.iter().position(|&id| Some(id) == self.selected) {
            Some(index) => index.saturating_add_signed(step).min(last),
            None if step == -(self.rows.len() as isize) => 0,
            None if step < 0 || step == self.rows.len() as isize => last,
            None => 0,
        };
        if self.selected != Some(self.rows[index]) || self.preview {
            self.invalidate_intent();
            self.dismiss_preview(cx);
            self.selected = Some(self.rows[index]);
            if !self.session && self.selected == self.recent {
                self.recent = None;
            }
        }
        self.center_selection(index);
        self.cancel_clear();
        cx.notify();
    }
    fn copy_action(&self, text: bool) -> Option<CopyAction> {
        if self.merge.is_some() {
            return None;
        }
        let row = RowAction {
            id: self.selected?,
            revision: self.intent,
        };
        let recognized = if text {
            self.extracted.as_ref()?;
            Some(self.visible_preview()?)
        } else {
            None
        };
        Some(CopyAction { row, recognized })
    }
    fn copy_button(
        &self,
        action: CopyAction,
        paste: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (key, label, hint) = if paste {
            ("paste", "粘贴", "粘贴到原窗口，Ctrl+Enter")
        } else if action.recognized.is_some() {
            (
                "copy-ocr",
                "复制文本",
                "复制识别文字，Ctrl+T，按住 Shift 可请求跳过历史",
            )
        } else {
            (
                "copy",
                "复制",
                "复制原条目，按住 Shift 点击以标记跳过历史，Ctrl+Enter 粘贴",
            )
        };
        let mode = move |shift| {
            if paste {
                CopyMode::Minimize
            } else {
                CopyMode::with_shift(shift)
            }
        };
        let stop = if paste {
            Stop::Paste
        } else if action.recognized.is_some() {
            Stop::CopyText
        } else {
            Stop::Copy
        };
        self.nav
            .button(stop, action.row.key(key), label, !paste)
            .aria_label(tr(hint))
            .tooltip(move |_, cx| {
                cx.new(|_| {
                    Hint(if paste {
                        "粘贴到呼出面板前的输入框"
                    } else if action.recognized.is_some() {
                        "Ctrl+T"
                    } else {
                        "Enter"
                    })
                })
                .into()
            })
            .aria_keyshortcuts(if paste {
                "Control+Enter"
            } else if action.recognized.is_some() {
                "Control+T"
            } else {
                "Enter"
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, w, cx| {
                    this.arm_copy(action, mode(event.modifiers.shift), w, cx)
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |this, _, _, _| {
                    // Copy and Paste share a row action. Only the button that
                    // armed this press may cancel it on an outside release.
                    if this.pending_copy.as_ref().is_some_and(|p| {
                        p.action == action
                            && !matches!(p.mode, CopyMode::Moment(_))
                            && (p.mode == CopyMode::Minimize) == paste
                    }) {
                        this.pending_copy = None;
                    }
                }),
            )
            .on_click(cx.listener(move |this, event, w, cx| match event {
                gpui::ClickEvent::Keyboard(_) | gpui::ClickEvent::Touch(_) => {
                    this.copy_now(action, mode(false), w, cx)
                }
                gpui::ClickEvent::Mouse(mouse) => {
                    this.release_copy(action, mode(mouse.up.modifiers.shift), w, cx)
                }
            }))
    }
    fn copy_notice(&mut self, action: CopyAction, message: &'static str) {
        if action.recognized.is_some() {
            if self.sheet.ocr.is_some() && action.recognized == self.visible_preview() {
                self.ocr_note = Some(message);
            }
        } else {
            self.status = message;
        }
    }
    fn arm_copy(&mut self, action: CopyAction, mode: CopyMode, w: &Window, cx: &mut Context<Self>) {
        self.pending_copy = None;
        // In a conversion, Ctrl+Enter and the regular copy shortcuts must not
        // paste or copy the entire original record. Ctrl+C still copies the selection.
        if self.sheet.converting_time()
            && !matches!(mode, CopyMode::Moment(_) | CopyMode::Selection)
        {
            self.status = locale::pick(
                "请先收起时间换算，再复制或粘贴整条记录",
                "Close the time conversion before copying or pasting the whole record",
                "請先收起時間換算，再複製或貼上整條記錄",
            );
            cx.notify();
            return;
        }
        if isolated_mode()
            || self.merge.is_some()
            || self.publishing
            || !action.valid(self.selected, self.intent, self.visible_preview())
            || !self.search_ready(cx)
        {
            return;
        }
        let Some(focus) = w.focused(cx) else { return };
        match panel_io::CopyTarget::capture(w) {
            Ok(target) => {
                self.pending_copy = Some(CopyIntent {
                    action,
                    mode,
                    focus,
                    target,
                    #[cfg(not(all(test, todo_view_tests)))]
                    origin: home::handle(w).and_then(platform_win::paste::Destination::get),
                    #[cfg(all(test, todo_view_tests))]
                    origin: None,
                })
            }
            Err(reason) => {
                self.copy_notice(action, reason);
                cx.notify();
            }
        }
    }
    fn copy_current(&self, request: &CopyIntent, w: &Window, cx: &App) -> bool {
        request
            .action
            .valid(self.selected, self.intent, self.visible_preview())
            && request.focus.is_focused(w)
            && self.search_ready(cx)
            && (!matches!(request.mode, CopyMode::Moment(_))
                || self.current_moment(request.action).is_some())
    }
    fn copy_now(&mut self, action: CopyAction, mode: CopyMode, w: &Window, cx: &mut Context<Self>) {
        if self.pending_copy.is_none() {
            self.arm_copy(action, mode, w, cx);
            self.release_copy(action, mode, w, cx);
        }
    }
    fn release_copy(
        &mut self,
        action: CopyAction,
        mode: CopyMode,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        // Never re-arm on mouse-up. A changed selection, focus or composition
        // may have invalidated the original press even if it now looks identical.
        let Some(request) = self.pending_copy.take() else {
            return;
        };
        if request.action != action || !self.copy_current(&request, w, cx) {
            if matches!(request.mode, CopyMode::Moment(_)) {
                self.copy_notice(action, "操作已变化，未复制");
                cx.notify();
            }
            return;
        }
        if request.mode != mode {
            self.copy_notice(action, "Shift 状态已变，未复制");
            cx.notify();
            return;
        }
        if let Err(reason) = request.target.verify(w) {
            self.copy_notice(action, reason);
            cx.notify();
            return;
        }
        let content = if mode == CopyMode::Selection {
            self.selected_text().map(Content::Text)
        } else if matches!(mode, CopyMode::Moment(_)) {
            self.current_moment(action)
                .map(|s| Content::Text(s.to_owned()))
        } else {
            self.history
                .get(action.row.id)
                .and_then(|item| action.content(item, self.extracted.as_deref()))
        };
        if let Some(content) = content {
            self.publishing = true;
            self.copy_notice(action, "正在准备复制…");
            self.cancel_clear();
            cx.notify();
            cx.spawn_in(w, async move |this, cx| {
                let prepared = cx
                    .background_spawn(async move { panel_io::prepare(&content) })
                    .await;
                let _ = this.update_in(cx, |this, w, cx| {
                    this.publishing = false;
                    if this.copy_current(&request, w, cx) {
                        let private =
                            matches!(request.mode, CopyMode::SkipHistory | CopyMode::Moment(true));
                        #[cfg(not(all(test, todo_view_tests)))]
                        let published = prepared.and_then(|p| {
                            let listening = this.recording.as_ref().map(|_| &this.read_access);
                            native::publish(p, &request.target, w, private, listening)
                        });
                        #[cfg(all(test, todo_view_tests))]
                        let published = prepared
                            .and_then(|p| fixture::publish(p, &request.target, w, private, cx));
                        let paste = request.mode.should_minimize(
                            published.as_ref().map(|_| ()).map_err(|e| *e),
                            || this.copy_current(&request, w, cx) && request.target.panel_active(w),
                        );
                        match published {
                            Ok(receipt) if paste => {
                                #[cfg(all(test, todo_view_tests))]
                                let receipt =
                                    receipt.expect("unexpected paste in a clipboard fixture");
                                this.paste(receipt, request.origin, w, cx)
                            }
                            Ok(_) if private => this.copy_notice(action, "已复制并标记跳过历史"),
                            Ok(_) if action.recognized.is_some() => {
                                this.copy_notice(action, "已复制文字");
                            }
                            Ok(_) => this.status = "已复制，可在目标应用粘贴。",
                            Err(message) => this.copy_notice(action, message),
                        }
                    } else if this.status == "正在准备复制…"
                        || this.ocr_note == Some("正在准备复制…")
                    {
                        this.copy_notice(action, "操作已变化，未复制");
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }
    fn pin(&mut self, cx: &mut Context<Self>) {
        if !self.search.read(cx).composing()
            && let Some(id) = self.selected
        {
            self.history.pin(id);
            // Keep OCR only if the selected row remains in this category.
            self.rebuild(Change::Pin(id), cx);
        }
    }
    fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        if self.selected.is_some() && !self.search.read(cx).composing() {
            self.invalidate_intent();
            if self.preview {
                self.dismiss_preview(cx);
                self.reveal_selection();
            } else {
                self.preview = true;
                self.sync_preview(cx);
            }
            cx.notify();
        }
    }
    fn remove(&mut self, cx: &mut Context<Self>) {
        if self.search_ready(cx)
            && let Some(id) = self.selected
        {
            // A pending manual read may be another copy of the removed row.
            // Only manual collection sets reading. Leave the listener alone.
            if self.reading {
                self.stop_reads();
            }
            self.history.remove(id);
            self.status = "已删除";
            self.rebuild(Change::Remove(id), cx);
        }
    }
    fn confirm_clear(&mut self, request: native::ClearRequest, cx: &mut Context<Self>) {
        if self.managing
            || self.confirming
            || self.publishing
            || self.pending_copy.is_some()
            || self.reading
            || self.archive.is_none()
            || prefs::clipboard_options() & prefs::ENABLED == 0
        {
            request.finish(3);
            return;
        }
        let count = if request.all {
            self.history.len()
        } else {
            self.history.counts() & 65535
        };
        if count == 0 {
            request.finish(4);
            return;
        }
        self.managing = true;
        let before = self.intent;
        cx.spawn(async move |panel, cx| {
            let confirmed = cx
                .background_spawn(async move { request.confirm(count) })
                .await;
            let action = panel.update(cx, |this, cx| {
                this.managing = false;
                if !confirmed {
                    return Err(0);
                }
                if this.intent != before
                    || this.publishing
                    || this.reading
                    || this.pending_copy.is_some()
                {
                    return Err(2);
                }
                this.stop_reads();
                this.history.clear_scope(request.all);
                let receipt = this.archive.as_mut().unwrap().0.flush(&this.history);
                this.apply_options(prefs::clipboard_options(), cx);
                this.refresh(this.selected, cx);
                Ok(receipt)
            });
            match action {
                Ok(Ok(receipt)) => request.finish(if receipt.recv().await == Ok(true) {
                    1
                } else {
                    5
                }),
                Ok(Err(code)) => request.finish(code),
                Err(_) => request.finish(3),
            }
        })
        .detach();
    }
    fn clear(&mut self, cx: &mut Context<Self>) {
        if self.managing || !self.search_ready(cx) || self.history.len() == 0 {
            return;
        }
        if self.filtered() {
            self.clear_filtered(cx);
            return;
        }
        if self.cleanup.reviewing() {
            self.invalidate_intent();
            cx.notify();
            return;
        }
        if !self.confirming {
            self.invalidate_intent();
            self.confirming = true;
            cx.notify();
            return;
        }
        // Stop pending collection as well as removing the visible rows.
        let resume = self.recording.is_some();
        self.stop_reads();
        self.history.clear_unpinned();
        if resume {
            self.apply_options(self.options, cx);
        }
        if !resume || self.recording.is_some() {
            self.status = "已清空普通记录";
        }
        self.refresh(self.selected, cx);
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.nav.palette = Palette::current(window);
        let p = self.nav.palette;
        if self.parked {
            self.menu_trail.clear();
            // A hidden listener can receive notifications and render frames.
            // Never recreate image tiles or the list until activation.
            return div().id("clipboard").size_full().bg(p.background);
        }
        self.cleanup.track_review(window, &self.history);
        let recording = self.recording.is_some();
        let selected = self.selected;
        let revision = self.intent;
        let resizing = crate::window_frame::resizing(window);
        self.grid.refresh_language();
        self.resize_grid(window, resizing);
        self.sheet.reflow(resizing, &self.nav.scroll);
        for old in self.history.retired.drain(..) {
            cx.drop_image(old, Some(&mut *window));
        }
        if let Some(view) = self.merge_document(window, cx) {
            return view;
        }
        self.prepare_sheet(cx);
        self.prepare_sheet_drag(window, cx);
        let owner = cx.entity().downgrade();
        let rows = self.rows.clone();
        let show_search = self.scan.show_progress(rows.is_empty(), cx);
        // The host can find the HWND before the inbox has restored the
        // archive. Avoid announcing an empty history or hiding session rows.
        let opening = self.opening_archive.is_some()
            && self.history.len() == 0
            && !self.scan.busy();
        let show_opening = self
            .opening_archive
            .as_mut()
            .is_some_and(|wait| wait.visible(opening, cx));
        let pinned = selected
            .and_then(|id| self.history.get(id))
            .is_some_and(|v| v.pinned);
        let preview = selected
            .filter(|_| self.preview)
            .and_then(|id| self.history.get(id));
        if let Some(item) = preview.filter(|item| item.content.image()) {
            self.menu_trail.clear();
            return self.image_sheet(item, cx);
        }
        div()
            .id("clipboard")
            .font_family("Segoe UI Variable Text")
            .relative()
            .role(Role::Application)
            .aria_label(tr("剪贴板历史"))
            .when(
                !self.scope_picker.is_open() && !self.scope_picker.trigger_focused(window),
                |d| d.key_context("ClipboardPanel"),
            )
            .size_full()
            .flex()
            .flex_col()
            .bg(p.background)
            .text_color(p.text)
            .on_action(cx.listener(|this, _: &Older, w, cx| this.move_from_key(1, w, cx)))
            .on_action(cx.listener(|this, _: &Newer, w, cx| this.move_from_key(-1, w, cx)))
            .capture_key_down(cx.listener(Self::shortcut))
            .on_mouse_move(cx.listener(Self::move_sheet_drag))
            .child(self.header(window, cx))
            .child(
                panel_chrome::body(p)
                    .id("clip-list")
                    .role(Role::List)
                    .aria_label(tr("剪贴板历史"))
                    .aria_keyshortcuts(if self.merge.is_some() {
                        "ArrowUp ArrowDown Space Enter Control+Enter Escape"
                    } else {
                        "ArrowUp ArrowDown ArrowLeft ArrowRight Space Delete Home End Enter Control+Enter"
                    })
                    .aria_description(if self.merge.is_some() {
                        tr("空格勾选，Ctrl+Enter 复核，Esc 取消")
                    } else if self.preview {
                        tr("正在查看全文，翻页键滚动内容，Esc 收起")
                    } else {
                        tr("方向键选择，回车复制，Ctrl+Enter 粘贴，空格预览")
                    })
                    .track_focus(self.nav.handle(Stop::History))
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                    .focus_visible(move |s| s.border_color(p.accent))
                    .when(show_search, |v| {
                        v.flex().items_center().justify_center().child(
                            div().debug_selector(|| "clip-search-progress".into())
                                .text_size(px(13.)).text_color(p.muted)
                                .child(self.scan.waiting_label()),
                        )
                    })
                    .when(show_opening, |v| {
                        v.flex().items_center().justify_center().child(
                            div().debug_selector(|| "clip-archive-loading".into())
                                .text_size(px(13.)).text_color(p.muted)
                                .child(locale::pick(
                                    "正在读取历史记录…",
                                    "Loading clipboard history…",
                                    "正在讀取歷史記錄…",
                                )),
                        )
                    })
                    .when(!opening && rows.is_empty() && !self.scan.busy(), |v| {
                        let unavailable = self.archive_unavailable && self.history.len() == 0;
                        v.flex()
                            .debug_selector(move || {
                                if unavailable { "clip-archive-error" } else { "clip-empty" }.into()
                            })
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .child(if unavailable {
                                locale::pick("暂时无法读取历史记录", "History unavailable", "暫時無法讀取歷史記錄")
                            } else if self.scan.failed() {
                                tr("部分历史暂时无法搜索，记录已保留")
                            } else if self.history.len() > 0 {
                                tr("暂无匹配记录")
                            } else if recording {
                                tr("等待下一次复制")
                            } else {
                                tr("还没有收录内容")
                            })
                            .child(div().text_sm().text_color(p.muted).child(
                                if unavailable && self.repairing {
                                    locale::pick("正在重新读取…", "Reloading…", "正在重新讀取…")
                                } else if unavailable {
                                    locale::pick(
                                        "点击上方的「重试」重新读取",
                                        "Use Retry above to reload",
                                        "點選上方的「重試」重新讀取",
                                    )
                                } else if self.history.len() > 0 {
                                    tr("试试其他分类或关键词")
                                } else {
                                    tr("开启记录后，在其他应用中复制内容")
                                },
                            ))
                    })
                    .when(!rows.is_empty(), |v| {
                        v.child(
                            list(self.list.clone(), move |line, _, cx| {
                                let Some(view)=owner.upgrade() else{return div().into_any_element()};
                                let panel = view.read(cx);
                                let element = panel.render_line(line, &owner);
                                if resizing {return element;}
                                let wanted = panel.line_tiles(line);
                                if !wanted.is_empty() {
                                    let weak = owner.clone();
                                    cx.defer(move |cx| {
                                        let _ = weak.update(cx, |panel, cx| panel.request_tiles(wanted, cx));
                                    });
                                }
                                element
                            }).size_full()
                        )
                    })
                    .when_some(preview, |v, item| v.child(self.detail(item, cx))),
            )
            .when(self.more && !self.preview,|v|v.child(
                self.nav.button(Stop::More,("more",revision),"加载下一页",false)
                    .on_click(cx.listener(move|this,_,_,cx|if this.intent==revision{this.more_rows(cx)}))
            ))
            .child(self.footer(pinned, revision, window, cx))
            .children(self.menu_trail.exit(self.menu.is_some(), 70., p.panel))
            .when_some(self.menu, |root, menu| {
                root.child(crate::motion::enter(self.menu_trail.track(self.image_menu(menu, window, cx)),
                    "clip-image-menu", crate::motion::Effect::Menu))
            })
    }
}

#[test]
fn interaction_a_ocr_copy_is_bound_to_one_preview_and_never_publishes_pixels() {
    let image = formats::Bitmap::from_session_pixels(1, 1, vec![8, 12, 22, 0]).unwrap();
    let mut item = Item::new(Content::Image(image)).unwrap();
    item.id = 7;
    let row = RowAction { id: 7, revision: 4 };
    let preview = preview::Request { id: 7, revision: 2 };
    let recognized = CopyAction {
        row,
        recognized: Some(preview),
    };
    let original = CopyAction {
        row,
        recognized: None,
    };
    let lines = "第一行\r\n第二行🧪";
    assert!(recognized.valid(Some(7), 4, Some(preview)));
    assert!(!recognized.valid(Some(7), 4, None));
    assert!(!recognized.valid(
        Some(7),
        4,
        Some(preview::Request {
            revision: 3,
            ..preview
        })
    ));
    assert!(!recognized.valid(Some(8), 4, Some(preview)));
    assert!(!recognized.valid(Some(7), 5, Some(preview)));
    assert!(recognized.content(&item, None).is_none());
    assert_eq!(
        recognized.content(&item, Some(lines)),
        Some(Content::Text(lines.into()))
    );
    assert_eq!(
        original.content(&item, Some(lines)),
        Some(item.content.clone())
    );
    assert!(CopyMode::with_shift(true) == CopyMode::SkipHistory);
    assert!(CopyMode::with_shift(false) == CopyMode::Standard);
}

#[test]
fn live_tools_ctrl_enter_requires_confirmed_copy_and_same_foreground_panel() {
    let row = RowAction { id: 7, revision: 3 };
    let minimize = |mode: CopyMode, result, selected, revision, active: bool| {
        mode.should_minimize(result, || row.valid(selected, revision) && active)
    };
    let mode = CopyMode::Minimize;
    assert!(minimize(mode, Ok(()), Some(7), 3, true));
    assert!(!minimize(mode, Err("写入失败"), Some(7), 3, true));
    assert!(!minimize(mode, Err("结果未知"), Some(7), 3, true));
    assert!(!minimize(mode, Ok(()), Some(8), 3, true));
    assert!(!minimize(mode, Ok(()), Some(7), 4, true));
    assert!(!minimize(mode, Ok(()), Some(7), 3, false));
    for mode in [CopyMode::Standard, CopyMode::SkipHistory] {
        assert!(!minimize(mode, Ok(()), Some(7), 3, true));
    }
}

#[test]
fn tool_batch_footer_press_expires_across_history_updates() {
    let press = RowAction {
        id: 3,
        revision: 15,
    };
    let replacement = RowAction {
        id: 4,
        revision: 16,
    };
    let restored = RowAction {
        id: 3,
        revision: 17,
    };
    for next in [replacement, restored] {
        assert_ne!(press.key("delete"), next.key("delete"));
        assert!(!press.valid(Some(next.id), next.revision));
    }
    assert_ne!(press.key("delete"), press.key("pin"));
    assert!(!press.valid(None, press.revision));
    assert!(press.valid(Some(3), press.revision));
}
