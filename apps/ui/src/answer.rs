//! The selection assistant runs only while its result window is alive. Text
//! travels through the private session pipe. Only the host can persist it.
use super::*;
use crate::ai::transcript;
use gpui::{EntityInputHandler, KeyDownEvent, ScrollHandle, Task};
use platform_win::{
    selection::Tool,
    session::{Ack, Kind, Pipe},
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use crate::palette::Palette;
use platform_win::{locale::tr, tr_format};
use text::{Document, Selection};

mod draft;
#[cfg(all(test, todo_view_tests))]
mod fixture;
mod native;
mod requests;
mod scroll;
mod surface;
mod text;
pub(crate) use text::reading::Reading;

struct Start {
    clipboard: Option<u32>,
    id: String,
    source: String,
    route: ai::Conversation,
    rect: [i32; 4],
    turns: Vec<Turn>,
    link: Pipe,
}

impl Start {
    fn receive(restore: bool) -> Option<Self> {
        if !restore {
            let offer = platform_win::session::selection_answer().ok()?;
            return Some(Self {
                clipboard: offer.clipboard,
                id: transcript::new_id(),
                source: offer.text,
                route: ai::conversation(offer.action)?,
                rect: offer.bounds,
                turns: Vec::new(),
                link: offer.pipe,
            });
        }
        let mut link = Pipe::connect(Kind::Answer).ok()?;
        let data = link.read_transcript().ok()?;
        let Some(saved) = transcript::replay(&data) else {
            let _ = link.respond(Ack::Rejected);
            return None;
        };
        let mut turns = vec![Turn::completed(None, saved.first)];
        turns.extend(
            saved
                .pairs
                .into_iter()
                .map(|(q, a)| Turn::completed(Some(q), a)),
        );
        Some(Self {
            clipboard: None,
            id: saved.id,
            source: saved.source,
            route: saved.route,
            rect: native::restore_anchor(),
            turns,
            link,
        })
    }
}

pub(super) fn launch(restore: bool) {
    let Some(start) = Start::receive(restore) else {
        return;
    };
    let rect = start.rect;
    gpui_platform::application().run(move |cx: &mut App| {
        input::bind(cx);
        cx.bind_keys([
            gpui::KeyBinding::new("ctrl-insert", input::Copy, Some("TextInput")),
            gpui::KeyBinding::new("shift-delete", input::Cut, Some("TextInput")),
            gpui::KeyBinding::new("shift-insert", input::Paste, Some("TextInput")),
            gpui::KeyBinding::new("ctrl-shift-v", input::Paste, Some("TextInput")),
        ]);
        let Some(options) = native::options(cx, rect) else {
            cx.quit();
            return;
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let window = cx.open_window(options, move |w, cx| cx.new(|cx| Answer::new(start, w, cx)));
        cx.spawn(async move |cx| {
            match window.await {
                Ok(window) => {
                    // Activating the GPUI application is a no-op on Windows.
                    // Release the view borrow before Win32 sends activation events.
                    if let Ok(Some(hwnd)) = window.update(cx, |_, w, _| home::handle(w)) {
                        native::present(hwnd);
                    }
                }
                Err(_) => cx.update(|cx| cx.quit()),
            }
        })
        .detach();
    });
}

enum Status {
    Streaming,
    Done,
    Stopped(&'static str),
    Failed(String),
}

struct Turn {
    question: Option<Document>,
    omitted: usize,
    raw: String,
    answer: Document,
    detail: Document,
    expanded: bool,
    preview: ScrollHandle,
    status: Status,
}

impl Turn {
    fn context(&self, original: &Document) -> Option<(String, String)> {
        matches!(self.status, Status::Done).then(|| {
            (
                self.question.as_ref().unwrap_or(original).text.to_string(),
                self.raw.clone(),
            )
        })
    }

    fn stop(&mut self, reason: &'static str) {
        self.status = Status::Stopped(reason);
        self.answer.stop_streaming();
    }

    fn completed(question: Option<String>, raw: String) -> Self {
        Self {
            answer: Document::markdown(&raw, false),
            raw,
            status: Status::Done,
            ..Self::new(question)
        }
    }
    fn new(question: Option<String>) -> Self {
        Self {
            question: question.map(Document::plain),
            omitted: 0,
            raw: String::new(),
            answer: Document::default(),
            detail: Document::default(),
            expanded: false,
            preview: ScrollHandle::new(),
            status: Status::Streaming,
        }
    }
}

enum Update {
    Accepted(usize),
    Delta(String),
    Detail(String),
    Finished(Result<(String, requests::Commit), String>),
}

struct Pending {
    question: String,
    retry: bool,
}

impl Pending {
    // Only a successfully answered new question consumes its draft. A retry
    // belongs to the previous turn, and a late IME edit belongs to the next.
    fn consumes_draft(&self, current: &str) -> bool {
        !self.retry && current.trim() == self.question
    }
}

struct Answer {
    clipboard: Option<u32>,
    id: String,
    link: Arc<Mutex<Pipe>>,
    recoverable: bool,
    tool: Tool,
    source: Document,
    turns: Vec<Turn>,
    route: Arc<crate::ai::Conversation>,
    requests: requests::Requests,
    stream: Option<Task<()>>,
    timeout: Option<Task<()>>,
    saving: Option<Task<()>>,
    focus: FocusHandle,
    buttons: surface::Buttons,
    input: Entity<input::TextInput>,
    edits: draft::Edits,
    pending: Option<Pending>,
    notice: Option<String>,
    copy_label: &'static str,
    reset_copy: Option<Task<()>>,
    selection: Option<Selection>,
    scroll: ScrollHandle,
    source_scroll: ScrollHandle,
    scrollbar: Option<scroll::Drag>,
    follow_stream: bool,
    pinned: bool,
    reclaim: Option<Task<()>>,
    window_size: gpui::Size<gpui::Pixels>,
    palette: Palette,
    flow: text::Viewport,
    resized: bool,
}

impl Drop for Answer {
    fn drop(&mut self) {
        self.requests.stop();
        self.save_size();
    }
}

const PLACEHOLDER: &str = "就上面的结果继续追问…";
const COPY: &str = "复制对话";
const MAX_QUESTION: usize = 2000;
const MAX_QUOTE: usize = 300;

// Match textarea maxlength and quote lengths in UTF-16 without splitting a pair.
fn clip(text: &str, units: usize) -> &str {
    let mut len = 0;
    for (index, c) in text.char_indices() {
        len += c.len_utf16();
        if len > units {
            return &text[..index];
        }
    }
    text
}

impl Answer {
    fn new(mut start: Start, w: &mut Window, cx: &mut Context<Self>) -> Self {
        crate::window_frame::install(w, cx, None);
        let focus = cx.focus_handle();
        let buttons = surface::Buttons::new(cx);
        let input = input::field(cx, w, PLACEHOLDER, PLACEHOLDER, 3, String::new());
        input.update(cx, |edit, _| edit.composer());
        cx.observe_in(&input, w, |this, edit, w, cx| {
            if edit.update(cx, |field, cx| this.edits.observe(field, w, cx)) {
                this.notice = None;
            }
            if !w.is_window_active() {
                // A final IME update can arrive after the activation event.
                this.mark(w, cx);
                this.arm_reclaim(w, cx);
            }
            cx.notify();
        })
        .detach();
        Self::attach(w, cx);
        w.focus(&focus, cx);
        let replay = !start.turns.is_empty();
        // Acknowledge restore only once a real result window exists.
        let recoverable = !replay || start.link.respond(Ack::Stored).is_ok();
        let mut this = Self::assemble(start, recoverable, focus, buttons, input, w);
        if replay {
            this.mark(w, cx);
            this.scroll.scroll_to_bottom();
        } else if this.clipboard.is_none() {
            this.request(None, false, w, cx);
        }
        this
    }

    fn assemble(
        start: Start, recoverable: bool, focus: FocusHandle, buttons: surface::Buttons,
        input: Entity<input::TextInput>, w: &Window,
    ) -> Self {
        let Start {
            clipboard,
            id,
            source,
            route,
            turns,
            link,
            ..
        } = start;
        let tool = route.tool;
        Self {
            clipboard,
            id,
            link: Arc::new(Mutex::new(link)),
            recoverable,
            tool,
            source: Document::plain(source),
            turns,
            route: Arc::new(route),
            requests: requests::Requests::default(),
            stream: None,
            timeout: None,
            saving: None,
            focus,
            buttons,
            input,
            edits: draft::Edits::default(),
            pending: None,
            notice: None,
            copy_label: COPY,
            reset_copy: None,
            selection: None,
            scroll: ScrollHandle::new(),
            source_scroll: ScrollHandle::new(),
            scrollbar: None,
            follow_stream: true,
            pinned: false,
            reclaim: None,
            window_size: w.bounds().size,
            palette: Palette::load(w),
            flow: text::Viewport::default(),
            resized: false,
        }
    }

    fn busy(&self) -> bool {
        self.requests.current().is_some()
    }

    fn display_label(&self) -> &str {
        if self.tool.slot().is_some() {
            &self.route.label
        } else {
            tr(&self.route.label)
        }
    }

    fn unavailable(&self) -> Option<String> {
        if let Some(message) = self.route.disabled {
            Some(message.into())
        } else if !matches!(self.turns.first().map(|t| &t.status), Some(Status::Done)) {
            Some("首次请求失败，无法继续追问，请重新划词".into())
        } else if self.turns.len().saturating_sub(1) >= self.route.limit {
            Some(tr_format!(
                "已达到最大追问轮数（{}），请重新划词开始新会话",
                "Follow-up limit reached ({}). Select text again to start a new chat.",
                "已達追問次數上限（{}），請重新劃詞開始新對話",
                self.route.limit
            ))
        } else {
            None
        }
    }

    fn confirm_clipboard(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;
        let Some(sequence) = self.clipboard else { return };
        if !w.is_window_active() || !self.turns.is_empty() || self.busy() { return; }
        if sequence == 0 || unsafe { GetClipboardSequenceNumber() } != sequence {
            self.notice = Some(tr("剪贴板内容已变化，请重新打开解释").to_owned());
            cx.notify();
            return;
        }
        self.clipboard = None;
        self.notice = None;
        w.focus(&self.focus, cx);
        self.request(None, false, w, cx);
        cx.notify();
    }

    fn request(
        &mut self,
        question: Option<String>,
        retry: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.clipboard.is_some() || self.busy()
            || (question.is_some() && self.route.disabled.is_some())
            || (retry && self.turns.len() < 2)
        {
            return;
        }
        // Only completed pairs go back to the provider. Failed/stopped turns
        // remain visible and copyable but never contaminate the next context.
        let count = self.turns.len() - usize::from(retry);
        let turns: Vec<_> = self.turns[..count]
            .iter()
            .filter_map(|turn| turn.context(&self.source))
            .collect();
        let original = self.source.text.to_string();
        let asked = question.clone();
        let route = self.route.clone();
        let id = self.id.clone();
        let link = Arc::downgrade(&self.link);
        let worker = self.requests.start(move |flag, sender| {
            let result =
                crate::ai::answer(&route, &original, &turns, asked.as_deref(), flag, |delta| {
                    if flag.load(Ordering::Acquire) {
                        return;
                    }
                    let message = match delta {
                        crate::ai::Fragment::Accepted(n) => Update::Accepted(n),
                        crate::ai::Fragment::Answer(v) => Update::Delta(v.to_owned()),
                        crate::ai::Fragment::Detail(v) => Update::Detail(v.to_owned()),
                    };
                    if sender.send_blocking(message).is_err() {
                        flag.store(true, Ordering::Release);
                    }
                });
            let record = result
                .as_ref()
                .ok()
                .filter(|_| !flag.load(Ordering::Acquire))
                .and_then(|text| {
                    transcript::encode(&id, &route, &original, &turns, asked.as_deref(), text)
                });
            requests::publish(sender, flag, result, || {
                record
                    .and_then(|bytes| {
                        let link = link.upgrade()?;
                        let mut pipe = link.lock().ok()?;
                        pipe.send_transcript(&bytes).ok()
                    })
                    .unwrap_or(Ack::Rejected)
            });
        });
        let Ok((flag, receiver)) = worker else {
            if question.is_none() {
                let mut first = Turn::new(None);
                first.status = Status::Failed("无法启动请求".into());
                self.turns.push(first);
            } else {
                self.notice = Some(if retry {
                    "重新生成失败，请重试".into()
                } else {
                    "追问发送失败，请重试".into()
                });
            }
            self.mark(w, cx);
            cx.notify();
            return;
        };
        if let Some(question) = question {
            self.pending = Some(Pending { question, retry });
        } else {
            self.turns.push(Turn::new(None));
        }
        self.notice = None;
        self.mark(w, cx);
        w.focus(&self.focus, cx);
        self.arm_timeout(w, cx);
        cx.notify();
        // Coalesce deltas into a single layout per frame. No polling is
        // scheduled while waiting on the provider or after a round ends.
        let executor = cx.background_executor().clone();
        self.stream = Some(cx.spawn_in(w, async move |view, cx| {
            let mut submitted = None;
            while let Ok(first) = receiver.recv().await {
                let mut chunk = String::new();
                let mut detail = String::new();
                let mut accepted = None;
                let mut done = None;
                for item in std::iter::once(first)
                    .chain(std::iter::from_fn(|| receiver.try_recv().ok()))
                    .take(32)
                {
                    match item {
                        Update::Accepted(n) => accepted = Some(n),
                        Update::Delta(delta) => chunk.push_str(&delta),
                        Update::Detail(value) => detail.push_str(&value),
                        Update::Finished(result) => {
                            done = Some(result);
                            break;
                        }
                    }
                }
                let finished = done.is_some();
                let mut cadence = 32;
                if view
                    .update_in(cx, |this, w, cx| {
                        if !this.requests.is_current(&flag) {
                            return;
                        }
                        if let Some(omitted) = accepted
                            && let Some(pending) = this.pending.take()
                        {
                            if pending.retry {
                                this.turns.pop();
                            }
                            this.turns.push(Turn {
                                omitted,
                                ..Turn::new(Some(pending.question.clone()))
                            });
                            this.selection = None;
                            this.follow_stream = true;
                            submitted = Some(pending);
                        }
                        if this.pending.is_some() {
                            // Rejected before the round started. Preserve both
                            // the draft and the last completed answer.
                            if let Some(result) = done {
                                this.pending = None;
                                this.notice = result.err();
                                this.finish(w, cx);
                                cx.notify();
                            }
                            return;
                        }
                        let turn = this.turns.last_mut().unwrap();
                        if !detail.is_empty() {
                            turn.detail = Document::plain(format!("{}{detail}", turn.detail.text));
                            if !turn.expanded && this.follow_stream {
                                turn.preview.scroll_to_bottom();
                            }
                        }
                        turn.raw.push_str(&chunk);
                        let mut commit = None;
                        turn.status = match done {
                            Some(Ok((text, save))) => {
                                turn.raw = text;
                                commit = Some(save);
                                Status::Done
                            }
                            Some(Err(message)) => Status::Failed(message),
                            None => Status::Streaming,
                        };
                        if !chunk.is_empty() || finished {
                            turn.answer.update_markdown(&turn.raw, !finished);
                        }
                        // A new delta invalidates the active Markdown layout.
                        // Coalesce more tokens during a live resize of long text.
                        if this.flow.dragging && turn.raw.len() + turn.detail.text.len() >= 2048 {
                            cadence = 80;
                        }
                        if finished {
                            if let Some(commit) = commit {
                                if submitted.as_ref().is_some_and(|question| {
                                    let input = this.input.read(cx);
                                    !input.composing() && question.consumes_draft(input.query())
                                }) {
                                    this.replace_input("", w, cx);
                                }
                                this.save(commit, w, cx);
                            }
                            this.finish(w, cx);
                        } else {
                            this.arm_timeout(w, cx);
                        }
                        if this.follow_stream {
                            this.scroll.scroll_to_bottom();
                        }
                        cx.notify();
                    })
                    .is_err()
                    || finished
                {
                    return;
                }
                executor.timer(Duration::from_millis(cadence)).await;
            }
            let _ = view.update_in(cx, |this, w, cx| {
                if this.requests.is_current(&flag) {
                    this.stop("生成已中断", w, cx);
                }
            });
        }));
    }

    fn save(&mut self, commit: requests::Commit, w: &mut Window, cx: &mut Context<Self>) {
        self.recoverable = false;
        let receipt = commit.accept();
        self.saving = Some(cx.spawn_in(w, async move |view, cx| {
            let ack = receipt.recv().await.unwrap_or(Ack::Rejected);
            let _ = view.update_in(cx, |this, w, cx| {
                this.recoverable = ack != Ack::Rejected;
                if !this.busy() && this.notice.is_none() {
                    this.notice = match ack {
                        Ack::Stored => None,
                        Ack::Busy => Some("本地保存失败，仅在本次运行中保留".into()),
                        Ack::Rejected => Some("对话暂时无法保存，已保留当前窗口".into()),
                    };
                }
                this.mark(w, cx);
                this.arm_reclaim(w, cx);
                cx.notify();
            });
        }));
    }

    fn arm_timeout(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(flag) = self.requests.current().cloned() else {
            return;
        };
        let timer = cx.background_executor().timer(Duration::from_secs(30));
        self.timeout = Some(cx.spawn_in(w, async move |view, cx| {
            timer.await;
            let _ = view.update_in(cx, |this, w, cx| {
                if this.requests.is_current(&flag) {
                    this.stop("请求超时，请检查网络后重试", w, cx)
                }
            });
        }));
    }

    fn finish(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.requests.finish();
        self.timeout = None;
        self.mark(w, cx);
        self.arm_reclaim(w, cx);
    }

    fn stop(&mut self, reason: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        if !self.requests.stop() {
            return;
        }
        self.stream = None;
        if self.pending.take().is_some() {
            self.notice = Some(if reason == "已停止生成" {
                "已取消本次追问".into()
            } else {
                reason.into()
            });
        } else if let Some(turn) = self.turns.last_mut() {
            turn.stop(reason);
        }
        self.finish(w, cx);
        cx.notify();
    }

    fn replace_input(&mut self, value: &str, w: &mut Window, cx: &mut Context<Self>) {
        self.edits.reset(value);
        self.input.update(cx, |field, cx| field.replace_all(value, w, cx));
    }

    fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.unavailable().is_some() || self.input.read(cx).composing() {
            return;
        }
        let question = clip(self.input.read(cx).query(), MAX_QUESTION)
            .trim()
            .to_owned();
        if !question.is_empty() {
            self.request(Some(question), false, w, cx);
        }
    }

    fn retry(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.input.read(cx).composing() {
            return;
        }
        if let Some(question) = self.turns.last().and_then(|t| t.question.as_ref()) {
            self.request(Some(question.text.to_string()), true, w, cx);
        }
    }

    fn quote(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let Some(text) = self.selected_answer() else {
            return;
        };
        let quoted = clip(text, MAX_QUOTE);
        let truncated = quoted.len() < text.len();
        let block = quoted
            .split('\n')
            .map(|line| format!("> {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        let existing = self.input.read(cx).query().trim();
        let available = MAX_QUESTION.saturating_sub(existing.encode_utf16().count() + 2);
        let clipped = clip(&block, available);
        if clipped.len() <= 2 {
            self.notice = Some("追问最多 2000 字，请缩短后再引用".into());
            cx.notify();
            return;
        }
        let draft = format!("{clipped}\n\n{existing}");
        self.replace_input(&draft, w, cx);
        w.focus(&self.input.focus_handle(cx), cx);
        self.selection = None;
        self.notice = if clipped.len() < block.len() {
            Some("引用已截断，追问最多 2000 字".into())
        } else {
            truncated.then(|| "引用已截断到 300 字".into())
        };
        cx.notify();
    }

    fn copy(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;
        let mut text = tr_format!(
            "【划词原文】\n{}", "[Selection]\n{}", "【劃詞原文】\n{}", self.source.text.trim()
        );
        for (i, turn) in self.turns.iter().enumerate() {
            if let Some(q) = &turn.question {
                text.push_str(&tr_format!(
                    "\n\n【追问 {i}】\n{}\n", "\n\n[Follow-up {i}]\n{}\n", "\n\n【追問 {i}】\n{}\n",
                    q.text.trim()
                ));
            } else {
                text.push_str(&tr_format!(
                    "\n\n【{}】\n", "\n\n[{}]\n", "\n\n【{}】\n", self.display_label()
                ));
            }
            let content = turn.raw.trim();
            text.push_str(content);
            let note = match turn.status {
                Status::Stopped(_) => "（已停止生成）",
                Status::Failed(_) => "（生成失败）",
                _ if content.is_empty() => "（无内容）",
                _ => continue,
            };
            if !content.is_empty() {
                text.push('\n');
            }
            text.push_str(tr(note));
        }
        text.truncate(clip(&text, 65536).len());
        let before = unsafe { GetClipboardSequenceNumber() };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        self.copy_label = if unsafe { GetClipboardSequenceNumber() } != before {
            "已复制"
        } else {
            "复制失败"
        };
        let timer = cx.background_executor().timer(Duration::from_millis(1500));
        self.reset_copy = Some(cx.spawn_in(w, async move |view, cx| {
            timer.await;
            let _ = view.update_in(cx, |this, _, cx| {
                this.copy_label = COPY;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let mods = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        if self.clipboard.is_some() && key == "escape" && !mods.modified() {
            w.remove_window();
            cx.stop_propagation();
            return;
        }
        if key == "tab" && !mods.control && !mods.alt && !mods.platform {
            if self.input.read(cx).composing() {
                return;
            }
            if mods.shift {
                w.focus_prev(cx);
            } else {
                w.focus_next(cx);
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.input.focus_handle(cx).is_focused(w) {
            if self.input.read(cx).composing() {
                return;
            }
            if mods.control && !mods.alt && !mods.platform && matches!(key, "z" | "y") {
                let redo = key == "y" || mods.shift;
                self.input
                    .update(cx, |field, cx| self.edits.restore(redo, field, w, cx));
                self.notice = None;
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if key == "enter" && !mods.shift {
                self.submit(w, cx);
                cx.stop_propagation();
            }
            return;
        }
        match key {
            "c" | "insert" if mods.control && !mods.alt => {
                if let Some(value) = self.selected_text() {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(value));
                }
            }
            "a" if mods.control => self.select_all(cx),
            "space" if !self.focus.is_focused(w) => return,
            _ if !mods.alt && !mods.platform && self.scroll_key(key, mods.shift, cx) => (),
            _ => return,
        }
        cx.stop_propagation();
    }
}
