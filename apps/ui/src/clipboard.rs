//! An independent opt-in session. No listener exists at startup.
#[cfg(feature = "input-probe")]
mod controlled;
mod formats;
mod history;
mod inbox;
#[cfg(feature = "input-probe")]
mod media_probe;
mod native;
mod navigation;
mod ocr;
#[cfg(feature = "input-probe")]
mod overlap;
mod paste;
mod preview;
#[cfg(feature = "input-probe")]
mod probe;
mod updates;
use super::*;
use formats::Content;
use gpui::{Div, EntityInputHandler, KeyDownEvent, Modifiers, MouseButton, Stateful, Task};
use history::{Category, History, Item};
use navigation::{Navigation, Stop};
use std::cell::Cell;
use std::sync::Arc;
use updates::{Change, ReadOrigin};

actions!(clips, [Older, Newer]);
const PREVIEW_EDGE: u32 = 768;

struct Recording {
    _listener: native::Listener,
    _events: Task<()>,
    reading: Rc<Cell<bool>>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum CopyMode {
    Standard,
    SkipHistory,
    Minimize,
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
    target: native::CopyTarget,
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
            Some(source) if source.id == item.id && matches!(item.content, Content::Image(_)) => {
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
    search: Entity<input::TextInput>,
    nav: Navigation,
    query: String,
    category: Category,
    counts: [usize; Category::TABS.len()],
    history: History,
    rows: Rc<Vec<usize>>,
    list: ListState,
    selected: Option<usize>,
    recent: Option<usize>,
    status: &'static str,
    recording: Option<Recording>,
    _inbox: Option<Task<()>>,
    reading: bool,
    media: bool,
    publishing: bool,
    intent: u64,
    pending_copy: Option<CopyIntent>,
    confirming: bool,
    preview: bool,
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
    gpui_platform::application().run(move |cx: &mut App| {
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
        input::bind(cx);
        cx.bind_keys([
            KeyBinding::new("down", Older, Some("ClipboardPanel")),
            KeyBinding::new("up", Newer, Some("ClipboardPanel")),
        ]);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let display_id = Some(display.id());
        let area = display.visible_bounds().size;
        let bounds = Bounds::centered(
            display_id,
            size(px(640.).min(area.width), px(700.).min(area.height)),
            cx,
        );
        let opening = cx.open_window(
            WindowOptions {
                display_id,
                focus: !probe && !media_probe && !passive,
                window_min_size: Some(size(px(520.).min(area.width), px(440.).min(area.height))),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Highlighter · 剪贴板".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |w, cx| {
                cx.new(|cx| {
                    let mut panel = Panel::new(w, cx);
                    panel.session = passive;
                    if session {
                        match inbox::start(cx) {
                            Ok(task) => panel._inbox = Some(task),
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
    request: native::ReadRequest,
    media: bool,
    cx: &gpui::AsyncApp,
) -> Result<Item, &'static str> {
    cx.background_spawn(async move {
        let content = native::collect(&request, media)?;
        if !request.active() {
            return Err("已取消收录");
        }
        Item::new(content)
    })
    .await
}

impl Panel {
    fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = input::field(
            cx,
            w,
            "搜索本次收录",
            "搜索文字、图片识字结果、尺寸或路径…  Ctrl+F",
            Stop::Search as isize + 1,
            String::new(),
        );
        let nav = Navigation::new(search.focus_handle(cx), cx);
        // Dynamic controls disappear after actions such as OCR completion,
        // removing the last row or leaving a preview. Restore a reachable stop.
        cx.on_focus_lost(w, |this, w, cx| {
            this.invalidate_intent();
            this.confirming = false;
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
            this.invalidate_intent();
            cx.notify();
        })
        .detach();
        cx.observe_window_activation(w, |this, w, cx| {
            if !w.is_window_active() {
                if this.session {
                    this.hide(w, cx);
                } else {
                    this.invalidate_intent();
                    this.confirming = false;
                }
                cx.notify();
            } else if this.session {
                w.focus(&this.search.focus_handle(cx), cx);
            }
        })
        .detach();
        cx.observe(&search, |this, field, cx| {
            let input = field.read(cx);
            if !input.composing() && input.query() != this.query {
                this.query = input.query().to_owned();
                this.refresh(None, cx);
            } else if input.composing() || input.selecting() {
                // A drag or cancelled composition may end with the exact
                // previous query. Do not revive a pending button press.
                this.invalidate_intent();
                this.confirming = false;
                cx.notify();
            }
        })
        .detach();
        Self {
            window: w.window_handle(),
            session: false,
            search,
            nav,
            query: String::new(),
            category: Category::All,
            counts: [0; Category::TABS.len()],
            history: History::default(),
            rows: Rc::default(),
            list: ListState::new(0, ListAlignment::Top, px(128.)),
            selected: None,
            recent: None,
            status: "仅保存在内存中，关窗即清空",
            recording: None,
            _inbox: None,
            reading: false,
            media: false,
            intent: 0,
            publishing: false,
            pending_copy: None,
            confirming: false,
            preview: false,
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
    fn invalidate_intent(&mut self) {
        self.intent += 1;
        self.pending_copy = None;
    }
    fn sync_preview(&mut self, cx: &mut Context<Self>) {
        self.preview_revision += 1;
        self.nav.scroll = gpui::ScrollHandle::new();
        self.scaling.changed();
        self.recognition.changed();
        self.extracted = None;
        self.ocr_note = None;
        if let Some(large) = self.large.take() {
            cx.drop_image(large, None);
        }
        if let Some(request) = self.visible_preview() {
            self.restore_ocr(request.id);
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
    fn show_lookup(&mut self, text: String, cx: &mut Context<Self>) -> bool {
        if !platform_win::session::valid_lookup(&text)
            || !self.search_ready(cx)
            || self.confirming
            || self.reading
            || self.recording.as_ref().is_some_and(|r| r.reading.get())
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
        self.query = text;
        self.category = Category::All;
        self.status = "已查找会话历史，未收录划词";
        self.refresh(None, cx);
        true
    }
    fn select_category(&mut self, category: Category, cx: &mut Context<Self>) {
        if !self.search_ready(cx) {
            return;
        }
        self.category = category;
        self.refresh(None, cx);
    }
    fn focus_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.search_ready(cx) {
            self.confirming = false;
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
        self.confirming = false;
        if native::sequence() != seq {
            self.status = "内容已更新，跳过旧请求";
        } else {
            let background = origin.background(self.intent, self.preview);
            let keep = self.selected.filter(|_| background);
            match result.and_then(|item| self.history.insert_preserving(item, keep)) {
                Ok(id) => {
                    let interrupted = self.publishing || self.pending_copy.is_some();
                    let change = if background {
                        Change::Background(id)
                    } else {
                        Change::Select(Some(id))
                    };
                    self.rebuild(change, cx);
                    self.status = if interrupted {
                        "已收录新内容，旧复制已取消"
                    } else if self.rows.contains(&id) {
                        "已收录到本次会话"
                    } else {
                        "已收录，当前筛选未显示"
                    };
                }
                Err(reason) => self.status = reason,
            }
        }
        cx.notify();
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
        self.invalidate_intent();
        self.reading = true;
        self.confirming = false;
        let media = self.media;
        let seq = native::sequence();
        let requests = self.read_access.requests();
        let request = requests(seq);
        let origin = ReadOrigin::Manual(self.intent);
        self.status = "正在读取剪贴板…";
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = read(request.clone(), media, cx).await;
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
        if self.search.read(cx).composing() {
            return;
        }
        self.invalidate_intent();
        self.stop_reads();
        self.media = !self.media;
        self.confirming = false;
        self.status = if self.media {
            "已启用图片和文件列表，记录已关闭"
        } else {
            "只收文字，记录已关闭"
        };
        cx.notify();
    }
    fn toggle(&mut self, cx: &mut Context<Self>) {
        if isolated_mode() || self.search.read(cx).composing() || self.reading {
            return;
        }
        self.invalidate_intent();
        self.confirming = false;
        if self.recording.is_some() {
            self.stop_reads();
            self.status = "已停止记录，现有条目保留到关窗";
        } else {
            let (tx, rx) = async_channel::bounded(1);
            match native::listen(tx) {
                Err(e) => self.status = e,
                Ok(listener) => {
                    let requests = self.read_access.requests();
                    let media = self.media;
                    let reading = Rc::new(Cell::new(false));
                    let in_flight = reading.clone();
                    let events = cx.spawn(async move |this, cx| {
                        while let Ok(seq) = rx.recv().await {
                            let request = requests(seq);
                            if !request.active() {
                                continue;
                            }
                            in_flight.set(true);
                            let result = read(request.clone(), media, cx).await;
                            in_flight.set(false);
                            if this
                                .update(cx, |this, cx| {
                                    if request.active() && seq == native::sequence() {
                                        this.apply(ReadOrigin::Listener, seq, result, cx);
                                    }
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
                        reading,
                    });
                    self.status = if media {
                        "正在收录新复制的文字、图片与文件列表"
                    } else {
                        "正在收录新复制的文字"
                    };
                }
            }
        }
        cx.notify();
    }
    // GPUI dispatches key bindings before capture, without the key repeat flag.
    // Keep only repeatable navigation bound and handle one-shot shortcuts here.
    fn shortcut(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if event.prefer_character_input || self.search.read(cx).composing() {
            return;
        }
        if self.navigate(event, w, cx) {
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
            "p" if modifiers == Modifiers::control() => |this, _, cx| this.toggle_preview(cx),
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
        let index = self
            .rows
            .iter()
            .position(|&id| Some(id) == self.selected)
            .unwrap_or_default()
            .saturating_add_signed(step)
            .min(self.rows.len() - 1);
        if self.selected != Some(self.rows[index]) {
            self.invalidate_intent();
            self.selected = Some(self.rows[index]);
            if self.selected == self.recent {
                self.recent = None;
            }
            self.sync_preview(cx);
        }
        if self.list.bounds_for_item(index).is_some() {
            self.list.scroll_to_reveal_item(index);
        } else {
            // Home/End can jump beyond every row measured by GPUI.
            self.list.scroll_to(gpui::ListOffset {
                item_ix: index,
                ..Default::default()
            });
        }
        self.confirming = false;
        cx.notify();
    }
    fn copy_action(&self, text: bool) -> Option<CopyAction> {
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
    fn copy_button(&self, action: CopyAction, cx: &mut Context<Self>) -> Stateful<Div> {
        let (key, label, hint) = if action.recognized.is_some() {
            (
                "copy-ocr",
                "复制文字",
                "复制识别文字，Ctrl+T，按住 Shift 可请求跳过历史",
            )
        } else {
            (
                "copy",
                "复制",
                "复制原条目，按住 Shift 点击以标记跳过历史，Ctrl+Enter 粘贴",
            )
        };
        let stop = if action.recognized.is_some() {
            Stop::CopyText
        } else {
            Stop::Copy
        };
        self.nav
            .button(stop, action.row.key(key), label, true)
            .aria_label(hint)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, w, cx| {
                    this.arm_copy(action, CopyMode::with_shift(event.modifiers.shift), w, cx)
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |this, _, _, _| {
                    // The sibling button also observes releases outside it.
                    if this
                        .pending_copy
                        .as_ref()
                        .is_some_and(|p| p.action == action)
                    {
                        this.pending_copy = None;
                    }
                }),
            )
            .on_click(cx.listener(move |this, event, w, cx| match event {
                gpui::ClickEvent::Keyboard(_) | gpui::ClickEvent::Touch(_) => {
                    this.copy_now(action, CopyMode::Standard, w, cx)
                }
                gpui::ClickEvent::Mouse(mouse) => this.release_copy(
                    action,
                    CopyMode::with_shift(mouse.up.modifiers.shift),
                    w,
                    cx,
                ),
            }))
    }
    fn arm_copy(&mut self, action: CopyAction, mode: CopyMode, w: &Window, cx: &mut Context<Self>) {
        self.pending_copy = None;
        if isolated_mode()
            || self.publishing
            || !action.valid(self.selected, self.intent, self.visible_preview())
            || !self.search_ready(cx)
        {
            return;
        }
        let Some(focus) = w.focused(cx) else { return };
        match native::CopyTarget::capture(w) {
            Ok(target) => {
                self.pending_copy = Some(CopyIntent {
                    action,
                    mode,
                    focus,
                    target,
                    origin: home::handle(w).and_then(platform_win::paste::Destination::get),
                })
            }
            Err(reason) => {
                self.status = reason;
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
            return;
        }
        if request.mode != mode {
            self.status = "Shift 状态已变，未复制";
            cx.notify();
            return;
        }
        if let Err(reason) = request.target.verify(w) {
            self.status = reason;
            cx.notify();
            return;
        }
        if let Some(content) = self
            .history
            .get(action.row.id)
            .and_then(|item| action.content(item, self.extracted.as_deref()))
        {
            self.publishing = true;
            self.status = "正在准备复制…";
            self.confirming = false;
            cx.notify();
            cx.spawn_in(w, async move |this, cx| {
                let prepared = cx
                    .background_spawn(async move { native::prepare(&content) })
                    .await;
                let _ = this.update_in(cx, |this, w, cx| {
                    this.publishing = false;
                    if this.copy_current(&request, w, cx) {
                        let private = request.mode == CopyMode::SkipHistory;
                        let listening = this.recording.as_ref().map(|_| &this.read_access);
                        let published = prepared.and_then(|p| {
                            native::publish(p, &request.target, w, private, listening)
                        });
                        let paste = request.mode.should_minimize(
                            published.as_ref().map(|_| ()).map_err(|e| *e),
                            || this.copy_current(&request, w, cx) && request.target.panel_active(w),
                        );
                        match published {
                            Ok(receipt) if paste => this.paste(receipt, request.origin, w, cx),
                            Ok(_) if private => this.status = "已复制并标记跳过历史",
                            Ok(_) if action.recognized.is_some() => {
                                this.status = "已复制识别文字，未新增条目"
                            }
                            Ok(_) => this.status = "已复制到系统剪贴板",
                            Err(message) => this.status = message,
                        }
                    } else if this.status == "正在准备复制…" {
                        this.status = "操作已变化，未复制";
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
            self.preview = !self.preview;
            self.sync_preview(cx);
            self.confirming = false;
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
            self.status = "已从本次会话移除";
            self.rebuild(Change::Remove(id), cx);
        }
    }
    fn clear(&mut self, cx: &mut Context<Self>) {
        if self.search.read(cx).composing() || self.history.len() == 0 {
            return;
        }
        if !self.confirming {
            self.invalidate_intent();
            self.confirming = true;
            cx.notify();
            return;
        }
        // Stop pending collection as well as removing the visible rows.
        self.stop_reads();
        self.history.clear_unpinned();
        self.status = "已停止记录并清空未置顶条目";
        self.refresh(self.selected, cx);
    }
}

fn button(id: impl Into<gpui::ElementId>, label: &'static str, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .cursor_pointer()
        .px_3()
        .py_2()
        .rounded_md()
        .text_sm()
        .flex_none()
        .bg(rgb(if active { 0x1759ae } else { 0xe9eff6 }))
        .text_color(rgb(if active { 0xffffff } else { 0x234260 }))
        .hover(move |v| v.bg(rgb(if active { 0x104a94 } else { 0xd8e5f4 })))
        .child(label)
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let recording = self.recording.is_some();
        let selected = self.selected;
        let revision = self.intent;
        let owner = cx.entity().downgrade();
        let rows = self.rows.clone();
        let pinned = selected
            .and_then(|id| self.history.get(id))
            .is_some_and(|v| v.pinned);
        let preview = selected
            .filter(|_| self.preview)
            .and_then(|id| self.history.get(id));
        let hint = match self.nav.focused(window) {
            Some(Stop::Recent) => "Enter 或 Ctrl+J 查看新项，不会复制或改动剪贴板",
            Some(Stop::Category) => "← → 切换分类    Home / End 首尾分类    ↓ 前往列表",
            Some(Stop::History | Stop::Search) if self.extracted.is_some() => {
                "Enter 复制原图    Ctrl+T 复制识别文字    Ctrl+Shift+T 文字跳过历史"
            }
            Some(Stop::History | Stop::Search) | None => {
                "Enter 复制    Ctrl+Enter 粘贴    Ctrl+Shift+C 跳过历史"
            }
            Some(Stop::CopyText) => "Enter 或空格复制文字    Ctrl+Shift+T 文字跳过历史",
            _ => "Enter 或空格操作当前按钮    Shift+Tab 返回上一处",
        };
        let status = if self.confirming {
            "再次清空以确认，置顶条目会保留"
        } else {
            self.status
        };
        div()
            .id("clipboard")
            .role(Role::Application)
            .aria_label("会话剪贴板")
            .key_context("ClipboardPanel")
            .size_full()
            .flex()
            .flex_col()
            .p_4()
            .gap_2()
            .bg(rgb(0xf6f8fb))
            .text_color(rgb(0x152d47))
            .on_action(cx.listener(|this, _: &Older, w, cx| this.move_from_key(1, w, cx)))
            .on_action(cx.listener(|this, _: &Newer, w, cx| this.move_from_key(-1, w, cx)))
            .capture_key_down(cx.listener(Self::shortcut))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(22.)).h(px(6.)).rounded_full().bg(rgb(0xffc847)))
                    .child(div().text_xl().child("剪贴板"))
                    .child(div().flex_1())
                    .when_some(self.recent, |row, id| {
                        row.child(
                            self.nav
                                .button(Stop::Recent, ("recent", revision), "查看新项", true)
                                .aria_label("跳到当前筛选中新收到的条目，Ctrl+J")
                                .aria_keyshortcuts("Control+J")
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    if this.intent == revision && this.recent == Some(id) {
                                        this.jump_to_recent(w, cx);
                                    }
                                })),
                        )
                    })
                    .child(
                        self.nav
                            .button(
                                Stop::Collect,
                                "collect",
                                if self.media {
                                    "收录当前内容"
                                } else {
                                    "收录当前文字"
                                },
                                false,
                            )
                            .aria_keyshortcuts("Control+I")
                            .on_click(cx.listener(|this, _, _, cx| this.collect(cx))),
                    )
                    .child(
                        self.nav
                            .button(
                                Stop::Listen,
                                "listen",
                                if recording {
                                    "停止记录"
                                } else {
                                    "记录新复制"
                                },
                                !recording,
                            )
                            .aria_keyshortcuts("Control+Shift+H")
                            .aria_toggled(if recording {
                                Toggled::True
                            } else {
                                Toggled::False
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.toggle(cx))),
                    ),
            )
            .child(
                div()
                    .border_1()
                    .border_color(rgb(if self.nav.handle(Stop::Search).is_focused(window) {
                        0x1759ae
                    } else {
                        0x92afd3
                    }))
                    .rounded_md()
                    .overflow_hidden()
                    .child(self.search.clone()),
            )
            .child(
                div()
                    .id("clip-categories")
                    .role(Role::TabList)
                    .aria_label("按类型筛选会话历史")
                    .flex()
                    .gap_1()
                    .flex_none()
                    .children(
                        Category::TABS
                            .into_iter()
                            .enumerate()
                            .map(|(index, category)| {
                                let name = category.name();
                                let active = self.category == category;
                                let count = self.counts[category as usize];
                                div()
                                    .id((name, revision))
                                    .role(Role::Tab)
                                    .aria_selected(active)
                                    .aria_position_in_set(index + 1)
                                    .aria_size_of_set(Category::TABS.len())
                                    .aria_label(format!("{name}，{count} 条，Ctrl+{}", index + 1))
                                    .flex()
                                    .flex_1()
                                    .justify_center()
                                    .py_1()
                                    .rounded_md()
                                    .text_sm()
                                    .cursor_pointer()
                                    .bg(rgb(if active { 0x1759ae } else { 0xe9eff6 }))
                                    .border_1()
                                    .border_color(rgb(if active { 0x1759ae } else { 0xe9eff6 }))
                                    .when(active, |tab| self.nav.track(Stop::Category, tab))
                                    .text_color(rgb(if active { 0xffffff } else { 0x234260 }))
                                    .hover(move |v| {
                                        v.bg(rgb(if active { 0x104a94 } else { 0xd8e5f4 }))
                                    })
                                    .child(format!("{name}  {count}"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if revision == this.intent {
                                            this.select_category(category, cx);
                                        }
                                    }))
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .text_color(rgb(0x536982))
                    .child(format!("{} / {} 条", rows.len(), self.history.len()))
                    .child(if recording {
                        " · 正在记录"
                    } else {
                        " · 未监听"
                    })
                    .child(div().flex_1())
                    .child(
                        self.nav
                            .button(
                                Stop::Media,
                                "media",
                                if self.media {
                                    "图片和文件已启用"
                                } else {
                                    "启用图片和文件"
                                },
                                self.media,
                            )
                            .aria_keyshortcuts("Control+Shift+M")
                            .aria_toggled(if self.media {
                                Toggled::True
                            } else {
                                Toggled::False
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_media(cx))),
                    )
                    .when(self.history.len() > 0, |row| {
                        row.child(
                            self.nav
                                .button(
                                    Stop::Clear,
                                    ("clear", revision),
                                    if self.confirming {
                                        "确认清空"
                                    } else {
                                        "清空未置顶"
                                    },
                                    false,
                                )
                                .aria_keyshortcuts("Control+Shift+Delete")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if revision == this.intent {
                                        this.clear(cx)
                                    }
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .rounded_lg()
                    .bg(rgb(0xffffff))
                    .border_1()
                    .border_color(rgb(0xdce4ee))
                    .overflow_hidden()
                    .id("clip-list")
                    .role(Role::List)
                    .aria_label("本次收录")
                    .aria_keyshortcuts("ArrowUp ArrowDown PageUp PageDown Home End Enter")
                    .aria_description(if self.preview {
                        "正在预览，翻页键滚动内容，方向键切换条目"
                    } else {
                        "方向键选择，回车复制，Ctrl+P 预览"
                    })
                    .track_focus(self.nav.handle(Stop::History))
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                    .focus_visible(|s| s.border_color(rgb(0x1759ae)))
                    .when(rows.is_empty(), |v| {
                        v.flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .child(if self.history.len() > 0 {
                                "没有匹配的条目"
                            } else if recording {
                                "等待下一次复制"
                            } else {
                                "还没有收录内容"
                            })
                            .child(div().text_sm().text_color(rgb(0x61738b)).child(
                                if self.history.len() > 0 {
                                    "试试其他分类或关键词"
                                } else {
                                    "收录一条，或开启记录后到其他应用复制"
                                },
                            ))
                    })
                    .when_some(preview, |v, item| {
                        let body = div()
                            .id(("preview", item.id))
                            .size_full()
                            .p_4()
                            .track_scroll(&self.nav.scroll)
                            .overflow_y_scroll();
                        let id = item.id;
                        let preview_revision = self.preview_revision;
                        v.child(match &item.content {
                            Content::Text(t) => {
                                body.child(t.replace("\r\n", "\n").replace('\r', "\n"))
                            }
                            Content::Files(paths) => body
                                .child(div().text_sm().text_color(rgb(0x536982)).mb_2().child(
                                    "仅保存路径，未读取文件。复制后粘贴时由目标应用访问文件。",
                                ))
                                .child(paths.join("\n")),
                            Content::Image(_) => body
                                .flex()
                                .flex_col()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(item.preview.clone())
                                        .child(div().flex_1())
                                        .when(self.extracted.is_none(), |row| {
                                            row.child(
                                                self.nav
                                                    .button(
                                                        Stop::Recognize,
                                                        ("ocr", self.preview_revision),
                                                        self.recognition
                                                            .ocr_label(id, self.preview_revision),
                                                        false,
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            if preview_revision
                                                                == this.preview_revision
                                                            {
                                                                this.recognize(id, cx)
                                                            }
                                                        },
                                                    )),
                                            )
                                        })
                                        .when_some(self.copy_action(true), |row, action| {
                                            row.child(
                                                self.nav
                                                    .button(
                                                        Stop::KeepText,
                                                        ("keep-ocr", self.preview_revision),
                                                        "收录识别文字",
                                                        false,
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            if preview_revision
                                                                == this.preview_revision
                                                            {
                                                                this.keep_text(id, cx)
                                                            }
                                                        },
                                                    )),
                                            )
                                            .child(self.copy_button(action, cx))
                                        }),
                                )
                                .when_some(self.ocr_note, |v, note| {
                                    v.child(
                                        div()
                                            .text_sm()
                                            .flex_none()
                                            .text_color(rgb(0x536982))
                                            .child(note),
                                    )
                                })
                                .when_some(
                                    self.large.clone().or_else(|| item.thumbnail.clone()),
                                    |v, image| {
                                        v.child(
                                            gpui::img(image)
                                                .w_full()
                                                .h(px(if self.extracted.is_some() {
                                                    166.
                                                } else {
                                                    313.
                                                }))
                                                .flex_none(),
                                        )
                                    },
                                )
                                .when_some(self.extracted.clone(), |v, text| {
                                    v.child(div().flex_none().child(text.replace("\r\n", "\n")))
                                }),
                        })
                    })
                    .when(!rows.is_empty() && preview.is_none(), |v| {
                        v.child(
                            list(self.list.clone(), move |index, _, cx| {
                                let Some(view) = owner.upgrade() else {
                                    return div().into_any_element();
                                };
                                let Some(&id) = rows.get(index) else {
                                    return div().into_any_element();
                                };
                                let Some(item) = view.read(cx).history.get(id) else {
                                    return div().into_any_element();
                                };
                                let current = selected == Some(id);
                                let weak = owner.clone();
                                div()
                                    .id(("clip", id))
                                    .role(Role::ListItem)
                                    .aria_label(item.preview.clone())
                                    .aria_description(if item.pinned {
                                        format!("已置顶，{}", item.detail)
                                    } else {
                                        item.detail.clone()
                                    })
                                    .aria_position_in_set(index + 1)
                                    .aria_size_of_set(rows.len())
                                    .aria_selected(current)
                                    .when(current, |row| row.aria_active_descendant())
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .px_4()
                                    .py_3()
                                    .cursor_pointer()
                                    .border_b_1()
                                    .border_color(rgb(0xe5ebf2))
                                    .bg(rgb(if current { 0xe3efff } else { 0xffffff }))
                                    .hover(move |s| {
                                        s.bg(rgb(if current { 0xdcecff } else { 0xf3f7fb }))
                                    })
                                    .when_some(item.thumbnail.clone(), |v, thumb| {
                                        v.child(
                                            gpui::img(thumb)
                                                .w(px(74.))
                                                .h(px(54.))
                                                .flex_none()
                                                .rounded_md(),
                                        )
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_base()
                                                    .text_ellipsis()
                                                    .child(item.preview.clone()),
                                            )
                                            .child(
                                                div().text_sm().text_color(rgb(0x576a80)).child(
                                                    format!(
                                                        "{}{}",
                                                        if item.pinned {
                                                            "已置顶  ·  "
                                                        } else {
                                                            ""
                                                        },
                                                        item.detail
                                                    ),
                                                ),
                                            ),
                                    )
                                    .on_click(move |_, w, cx| {
                                        let _ = weak.update(cx, |this, cx| {
                                            if this.rows.get(index) == Some(&id)
                                                && this.search_ready(cx)
                                                && !this.preview
                                            {
                                                this.invalidate_intent();
                                                this.selected = Some(id);
                                                if this.recent == Some(id) {
                                                    this.recent = None;
                                                }
                                                this.confirming = false;
                                                w.focus(&this.search.focus_handle(cx), cx);
                                                cx.notify();
                                            }
                                        });
                                    })
                                    .into_any_element()
                            })
                            .size_full(),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("clipboard-status")
                            .role(Role::Status)
                            .aria_label(status)
                            .flex_1()
                            .text_sm()
                            .text_color(rgb(0x536982))
                            .child(status),
                    )
                    .when_some(selected, |v, id| {
                        let action = RowAction { id, revision };
                        v.child(
                            self.nav
                                .button(
                                    Stop::Preview,
                                    action.key("preview"),
                                    if self.preview { "列表" } else { "预览" },
                                    false,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if action.valid(this.selected, this.intent) {
                                        this.toggle_preview(cx);
                                    }
                                })),
                        )
                        .child(
                            self.nav
                                .button(
                                    Stop::Pin,
                                    action.key("pin"),
                                    if pinned { "取消置顶" } else { "置顶" },
                                    false,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if action.valid(this.selected, this.intent) {
                                        this.pin(cx);
                                    }
                                })),
                        )
                        .child(
                            self.nav
                                .button(Stop::Remove, action.key("delete"), "移除", false)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if action.valid(this.selected, this.intent) {
                                        this.remove(cx);
                                    }
                                })),
                        )
                        .child(self.copy_button(
                            CopyAction {
                                row: action,
                                recognized: None,
                            },
                            cx,
                        ))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .text_sm()
                    .text_color(rgb(0x526880))
                    .child(hint)
                    .child(if self.recent.is_some() {
                        "Ctrl+J 查看新项    ↑↓ 切换条目    Ctrl+F 搜索    Ctrl+P 切换预览"
                    } else if self.preview {
                        "Tab 切换焦点    ↑↓ 切换条目    PgUp/PgDn 翻页    Esc 返回列表"
                    } else {
                        "Tab 切换焦点    Ctrl+1–5 分类    Ctrl+F 搜索    Ctrl+P 预览    Esc 关闭"
                    }),
            )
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
