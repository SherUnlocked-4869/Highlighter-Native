//! Only UI-thread state decides which child receives an item. No HWND message
//! carries an offer, a pointer, or permission to read the system clipboard.
use super::*;
use platform_win::session::{Ack, ImageAction, Kind, Offer, Pipe, SelectionFallbacks};
use std::{
    io::{self, PipeReader, PipeWriter},
    os::windows::io::AsRawHandle,
    sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel},
    thread,
};
use windows_sys::Win32::System::IO::CancelSynchronousIo;

pub(crate) const ARRIVAL: u32 = WM_APP + 44;
pub(crate) const RECEIPT: u32 = WM_APP + 45;
pub(crate) const TRANSFER_TIMER: usize = 44;
const LIMIT: Duration = Duration::from_secs(7);
const BUSY: &str = "剪贴板正在处理其他操作，请稍后再试";
const UNKNOWN: &str = "未收到回执，请查看剪贴板面板";

mod answers;
mod compatibility;
pub(crate) use answers::{explain_clipboard, has_answer, restore_answer};

#[cfg(feature = "session-probe")]
mod overlap;
#[cfg(feature = "session-probe")]
pub use overlap::overlap_probe;
#[cfg(feature = "session-probe")]
mod probe;
#[cfg(feature = "session-probe")]
pub use probe::session_probe;

struct Handles(PipeReader, PipeWriter);
impl Handles {
    fn take(child: &mut UiChild) -> io::Result<Self> {
        Ok(Self(
            child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?,
            child.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?,
        ))
    }
    fn connect(self, kind: Kind) -> io::Result<Pipe> {
        Pipe::host(self.0, self.1, kind)
    }
}

enum Link {
    Fresh(Handles),
    Ready(Pipe),
}

enum Payload {
    Selection(Selection),
    Screenshot(surface::Snapshot, ImageAction),
}

impl Link {
    fn connect(self) -> io::Result<Pipe> {
        match self {
            Self::Fresh(handles) => handles.connect(Kind::Panel),
            Self::Ready(pipe) => Ok(pipe),
        }
    }
    fn send(self, payload: Payload, until: Instant) -> io::Result<(Pipe, Ack)> {
        let mut pipe = self.connect()?;
        // A new GPUI process may have taken time to initialize. Recheck the
        // originating control after handshake, immediately before the write.
        if Instant::now() >= until {
            return Ok((pipe, Ack::Rejected));
        }
        let result = match payload {
            Payload::Selection(item) => {
                item.deliver(Target::current(), Instant::now(), |text| {
                    match item.action {
                        SelectionAction::Collect => pipe.offer_text(text),
                        SelectionAction::Lookup => pipe.lookup(text),
                        SelectionAction::Todo
                        | SelectionAction::Browse(_)
                        | SelectionAction::Answer(..)
                        | SelectionAction::ImageTranslation(_) => Ok(Ack::Rejected),
                    }
                })?
            }
            Payload::Screenshot(image, action) => {
                let (width, height, pixels) = image.frame();
                let receipt = pipe.begin_image(action, width, height, pixels)?;
                // Synchronous pipe write completed. Drop the cropped bitmap
                // before the panel builds its previews or waits for the UI.
                drop(image);
                receipt.read()?
            }
        };
        Ok((pipe, result))
    }
}

enum Source {
    Toolbar {
        reply: SyncSender<Ack>,
        lookup: Option<(u32, Target)>,
    },
    Editor {
        hwnd: HWND,
        token: usize,
        action: ImageAction,
    },
}

struct Pending {
    source: Source,
    pid: u32,
    until: Instant,
    result: Receiver<(Pipe, Ack)>,
    worker: thread::JoinHandle<()>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SelectionAction {
    Collect,
    Lookup,
    Todo,
    Browse(bool),
    Answer(Tool, [i32; 4]),
    ImageTranslation(Option<[i32; 4]>),
}

struct Selection {
    action: SelectionAction,
    text: String,
    reply: SyncSender<Ack>,
    until: Instant,
    target: Target,
    running: Box<dyn Fn() -> bool + Send>,
}

impl Selection {
    fn valid(&self, current: Option<Target>, now: Instant) -> bool {
        now < self.until && self.target.accepts(current) && (self.running)()
    }

    fn deliver(
        &self,
        current: Option<Target>,
        now: Instant,
        send: impl FnOnce(&str) -> io::Result<Ack>,
    ) -> io::Result<Ack> {
        if self.valid(current, now) {
            send(&self.text)
        } else {
            Ok(Ack::Rejected)
        }
    }
}

#[test]
fn intent_guard_cold_panel_drops_changed_expired_and_cancelled_selections() {
    use std::sync::atomic::AtomicBool;
    let now = Instant::now();
    let target = Target {
        window: 42,
        pid: 8,
        thread: 11,
        focus: 43,
        owner: 0,
        sequence: 13,
    };
    let live = Arc::new(AtomicBool::new(true));
    let watch = live.clone();
    let item = Selection {
        action: SelectionAction::Collect,
        target,
        text: "original".into(),
        reply: sync_channel(1).0,
        until: now + Duration::from_secs(1),
        running: Box::new(move || watch.load(Ordering::Relaxed)),
    };
    assert!(item.valid(Some(target), now));
    let blocked = |current, at| {
        assert_eq!(
            item.deliver(current, at, |_| panic!("wrote a stale selection"))
                .unwrap(),
            Ack::Rejected
        );
    };
    blocked(
        Some(Target {
            focus: 45,
            ..target
        }),
        now,
    );
    blocked(
        Some(Target {
            owner: 12,
            ..target
        }),
        now,
    );
    blocked(Some(target), item.until);
    assert_eq!(
        item.deliver(Some(target), now, |text| {
            assert_eq!(text, "original");
            Ok(Ack::Stored)
        })
        .unwrap(),
        Ack::Stored
    );
    live.store(false, Ordering::Relaxed);
    blocked(Some(target), now);
}

#[derive(Default)]
pub(super) struct Relay {
    incoming: Option<Receiver<Selection>>,
    cancelled: Option<Arc<std::sync::atomic::AtomicBool>>,
    pub(super) answers: answers::Answers,
    panel: Option<Link>,
    pending: Option<Pending>,
}

impl Relay {
    pub(super) fn stop(&mut self, hwnd: HWND) {
        self.cancel_toolbar();
        self.answers.cancel(hwnd);
        self.answers = answers::Answers::default();
        if let Some(pending) = self.pending.take() {
            unsafe {
                KillTimer(hwnd, TRANSFER_TIMER);
                CancelSynchronousIo(pending.worker.as_raw_handle());
            }
        }
        self.panel.take();
    }

    pub(super) fn cancel_toolbar(&mut self) {
        if let Some(flag) = self.cancelled.take() {
            flag.store(true, Ordering::Release);
        }
        self.incoming.take();
    }

    pub(super) fn toolbar(
        &mut self,
        host: HWND,
        mut child: UiChild,
        until: Instant,
        target: Target,
        custom: Vec<(Tool, String, usize)>,
        gesture: bool,
    ) -> io::Result<TimedChild> {
        let handles = Handles::take(&mut child)?;
        let host = host as usize;
        let owner = child.expire_at(until, move |pid| unsafe {
            PostMessageW(host as HWND, TOOLBAR_EXITED, pid as usize, 0);
        })?;
        let running = Box::new(owner.running_check());
        let pid = owner.pid;
        let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancelled = flag.clone();
        let (tx, rx) = sync_channel(1);
        thread::Builder::new()
            .name("selection-receipt".into())
            .spawn(move || {
                let Ok(mut link) = handles.connect(Kind::Text) else {
                    return;
                };
                let fallbacks = SelectionFallbacks {
                    clipboard: crate::home::clipboard_fallback(),
                    winc: gesture
                        && target.focus == target.window
                        && crate::home::winc_ocr_allowed()
                        && target.is_winc_editor(),
                };
                if cancelled.load(Ordering::Acquire)
                    || link.send_buttons(&custom, fallbacks).is_err()
                {
                    return;
                }
                if fallbacks.winc
                    && link
                        .serve_winc_ocr(|mask| {
                            crate::local_ocr::winc(mask, || {
                                Instant::now() < until
                                    && target.accepts(Target::current())
                                    && selection::toolbar_pending(host, pid, selection::WINC_READ)
                            })
                        })
                        .is_err()
                {
                    return;
                }
                let mut target = target;
                if fallbacks.clipboard
                    && link
                        .serve_selection_source(|range| {
                            let (next, text) =
                                compatibility::read(host as HWND, target, range, || {
                                    !cancelled.load(Ordering::Acquire)
                                        && Instant::now() < until
                                        && (running)()
                                        && (!gesture
                                            || selection::toolbar_pending(
                                                host,
                                                pid,
                                                selection::AUTO_READ,
                                            ))
                                })?;
                            target = next;
                            Some((next.sequence, text))
                        })
                        .is_err()
                {
                    return;
                }
                let (action, text) = match link.receive() {
                    Ok(Offer::Text(text)) => (SelectionAction::Collect, text),
                    Ok(Offer::Lookup(text)) => (SelectionAction::Lookup, text),
                    Ok(Offer::Todo(text)) => (SelectionAction::Todo, text),
                    Ok(Offer::Search(text)) => (SelectionAction::Browse(false), text),
                    Ok(Offer::OpenLink(text)) => (SelectionAction::Browse(true), text),
                    Ok(Offer::Answer(tool, text, bounds)) => {
                        (SelectionAction::Answer(tool, bounds), text)
                    }
                    Ok(Offer::ImageTranslation(bounds)) => {
                        (SelectionAction::ImageTranslation(bounds), String::new())
                    }
                    _ => return,
                };
                let (reply, receipt) = sync_channel(1);
                if tx
                    .try_send(Selection {
                        action,
                        text,
                        reply,
                        until,
                        target,
                        running,
                    })
                    .is_ok()
                    && unsafe { PostMessageW(host as HWND, ARRIVAL, 0, 0) } != 0
                    && let Ok(ack) =
                        receipt.recv_timeout(until.saturating_duration_since(Instant::now()))
                {
                    let _ = link.respond(ack);
                }
            })?;
        self.cancelled = Some(flag);
        self.incoming = Some(rx);
        Ok(owner)
    }
}

impl Tools {
    pub(super) fn ensure_panel(&mut self) -> Result<u32, &'static str> {
        if let Some(child) = self.clipboard.as_ref().filter(|c| !c.exited()) {
            return Ok(child.id());
        }
        if self.relay.pending.is_some() {
            return Err(BUSY);
        }
        // The child must never activate itself after slow initialization.
        // Only a still-current host request may bring its panel forward.
        let args = ["--clipboard", "--session-pipe", "--session-passive"];
        let mut child = child_path("highlighter-native.exe")
            .and_then(|exe| UiChild::spawn(&exe, &args, true))
            .map_err(|_| "无法启动剪贴板")?;
        let handles = Handles::take(&mut child).map_err(|_| "无法连接剪贴板")?;
        let pid = child.id();
        self.relay.panel = Some(Link::Fresh(handles));
        self.clipboard = Some(child);
        Ok(pid)
    }

    fn submit(&mut self, host: HWND, source: Source, payload: Payload) -> Result<(), &'static str> {
        if self.relay.pending.is_some() {
            return Err(BUSY);
        }
        let pid = self.ensure_panel()?;
        let link = self
            .relay
            .panel
            .take()
            .ok_or("连接已断开，请先查看面板并保留所需内容")?;
        // Completion is event driven. Keep a slow fallback only while an
        // exchange is active in case the worker exits or the queue is full.
        let until = Instant::now() + LIMIT;
        if unsafe { SetTimer(host, TRANSFER_TIMER, 1000, None) } == 0 {
            self.relay.panel = Some(link);
            return Err("无法设置收录时限");
        }
        let (tx, result) = sync_channel(1);
        let window = host as usize;
        let worker = thread::Builder::new()
            .name("panel-offer".into())
            .spawn(move || {
                if let Ok(response) = link.send(payload, until) {
                    let _ = tx.try_send(response);
                }
                drop(tx);
                unsafe {
                    PostMessageW(window as HWND, RECEIPT, 0, 0);
                }
            })
            .map_err(|_| {
                unsafe {
                    KillTimer(host, TRANSFER_TIMER);
                }
                "无法启动收录任务"
            })?;
        self.relay.pending = Some(Pending {
            source,
            pid,
            until,
            result,
            worker,
        });
        Ok(())
    }
}

pub(crate) fn send_image(
    hwnd: HWND,
    token: usize,
    image: surface::Snapshot,
    action: ImageAction,
) -> Result<(), &'static str> {
    STATE.with_borrow_mut(|s| {
        let tools = s.tools.as_mut().ok_or("仅托盘模式支持图片收录")?;
        tools.submit(
            s.icon.hWnd,
            Source::Editor {
                hwnd,
                token,
                action,
            },
            Payload::Screenshot(image, action),
        )
    })
}

// Shell activation runs outside the short-lived toolbar job. Only HTTP(S)
// URLs leave the process and only on an explicit Search or Open click.
fn web_url(text: &str, open: bool, engine: u8) -> Option<String> {
    use std::fmt::Write;
    if open {
        let value = text.trim();
        if value.is_empty() || value.contains(char::is_control) || value.contains(['\\', '"']) {
            return None;
        }
        let (scheme, rest) = value.split_once("://").unwrap_or(("http", value));
        if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
            return None;
        }
        let host = rest.split(['/', '?', '#']).next()?;
        if host.is_empty() || host.contains(char::is_whitespace) || host.contains('@') {
            return None;
        }
        if !host.starts_with('[')
            && let Some((_, port)) = host.split_once(':')
        {
            port.parse::<u16>().ok()?;
        }
        return Some(format!("{scheme}://{}", rest.replace(' ', "%20")));
    }
    let mut url = String::from(match engine {
        1 => "https://www.baidu.com/s?wd=",
        2 => "https://www.google.com/search?q=",
        _ => "https://www.bing.com/search?q=",
    });
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            url.push(b as char);
        } else {
            write!(&mut url, "%{b:02X}").ok()?;
        }
    }
    Some(url)
}

fn browse(item: Selection, open: bool, engine: u8) {
    let Some(url) = web_url(&item.text, open, engine) else {
        let _ = item.reply.try_send(Ack::Rejected);
        return;
    };
    let url = wide(&url);
    let fallback = item.reply.clone();
    let job = thread::Builder::new()
        .name("selection-url".into())
        .spawn(move || {
            let ok = item.valid(Target::current(), Instant::now())
                && unsafe {
                    ShellExecuteW(
                        null_mut(),
                        w!("open"),
                        url.as_ptr(),
                        null_mut(),
                        null_mut(),
                        SW_SHOWNORMAL,
                    ) as isize
                        > 32
                };
            let _ = item
                .reply
                .try_send(if ok { Ack::Stored } else { Ack::Rejected });
        });
    if job.is_err() {
        let _ = fallback.try_send(Ack::Busy);
    }
}

pub(crate) fn incoming(host: HWND) {
    let mut crop = None;
    let mut todo = None;
    STATE.with_borrow_mut(|s| {
        let Some(tools) = s.tools.as_mut() else {
            return;
        };
        let Some(item) = tools
            .relay
            .incoming
            .as_ref()
            .and_then(|rx| rx.try_recv().ok())
        else {
            return;
        };
        tools.relay.cancel_toolbar();
        let requested = match &item.action {
            SelectionAction::Collect => Tool::Collect,
            SelectionAction::Lookup => Tool::Lookup,
            SelectionAction::Todo => Tool::Todo,
            SelectionAction::Browse(true) => Tool::Open,
            SelectionAction::Browse(false) => Tool::Search,
            SelectionAction::Answer(tool, _) => *tool,
            SelectionAction::ImageTranslation(_) => Tool::ImageTranslate,
        };
        if !tools.selection_enabled()
            || !tools.tool_enabled(requested)
            || !item.valid(Target::current(), Instant::now())
        {
            let _ = item.reply.try_send(Ack::Rejected);
            return;
        }
        let reply = item.reply.clone();
        let Some(bar) = tools
            .toolbar
            .as_ref()
            .filter(|bar| bar.child.running() && matches!(bar.next, NextToolbar::Idle))
        else {
            let _ = reply.try_send(Ack::Rejected);
            return;
        };
        let lookup = match item.action {
            SelectionAction::Collect => None,
            SelectionAction::Todo => {
                if s.game_mode || !bar.owns(bar.window as HWND) {
                    let _ = reply.try_send(Ack::Rejected);
                } else {
                    todo = Some(item);
                }
                return;
            }
            SelectionAction::ImageTranslation(bounds) => {
                let window = bar.window as HWND;
                if s.game_mode || !bar.owns(window) || unsafe { IsWindowVisible(window) != 0 } {
                    let _ = reply.try_send(Ack::Rejected);
                } else {
                    crop = Some((item, bounds));
                }
                return;
            }
            SelectionAction::Browse(open) => {
                browse(item, open, tools.actions.engine);
                return;
            }
            SelectionAction::Answer(tool, bounds) => {
                if let Err(ack) = tools.relay.answers.open(host, item, tool, bounds) {
                    let _ = reply.try_send(ack);
                }
                return;
            }
            SelectionAction::Lookup => Some((bar.child.pid, item.target)),
        };
        if let Err(reason) = tools.submit(
            host,
            Source::Toolbar {
                reply: reply.clone(),
                lookup,
            },
            Payload::Selection(item),
        ) {
            tools.notice = Some(reason);
            let _ = reply.try_send(if reason == BUSY {
                Ack::Busy
            } else {
                Ack::Rejected
            });
        }
    });
    // Launch an editor only after the current toolbar and the selected
    // source have been checked. Never reuse the clipboard relay for To-do.
    if let Some(item) = todo {
        use crate::todo::runtime::{Transfer, request_import};
        let ack = if !item.valid(Target::current(), Instant::now()) {
            Ack::Rejected
        } else if request_import(Transfer {
            text: item.text,
            source: "划词".into(),
            ..Default::default()
        }).is_ok() {
            Ack::Stored
        } else {
            Ack::Rejected
        };
        let _ = item.reply.try_send(ack);
    }
    // Capturing a display creates windows and may synchronously reenter the
    // host. Release the state borrow first and recheck the original target.
    if let Some((item, bounds)) = crop {
        if item.valid(Target::current(), Instant::now()) {
            let _ = item.reply.try_send(Ack::Stored);
            surface::translation_selection(host, bounds);
        } else {
            let _ = item.reply.try_send(Ack::Rejected);
        }
    }
}

pub(crate) fn poll(host: HWND) {
    let completed = STATE.with_borrow_mut(|s| {
        let relay = &mut s.tools.as_mut()?.relay;
        relay.answers.poll(host);
        let pending = relay.pending.as_ref()?;
        let ack = match pending.result.try_recv() {
            Ok((pipe, ack)) => {
                relay.panel = Some(Link::Ready(pipe));
                Some(ack)
            }
            Err(TryRecvError::Empty) if Instant::now() < pending.until => return None,
            Err(_) => {
                // Keep the session (and existing entries) alive even when the
                // channel breaks. An unanswered request is never retried.
                unsafe {
                    CancelSynchronousIo(pending.worker.as_raw_handle());
                }
                None
            }
        };
        unsafe {
            KillTimer(host, TRANSFER_TIMER);
        }
        Some((relay.pending.take()?, ack))
    });
    let Some((pending, ack)) = completed else {
        return;
    };
    match pending.source {
        Source::Toolbar { reply, lookup } => {
            // Only the explicit lookup action may bring the session forward.
            // A newer hotkey, focus switch, timeout or lost receipt cancels
            // activation. The already applied query is never resent.
            if let (Some((pid, target)), Some(Ack::Stored)) = (lookup, ack)
                && Instant::now() < pending.until
                && STATE.with_borrow(|s| {
                    s.tools.as_ref().is_some_and(|tools| {
                        tools.selection_enabled()
                            && tools.toolbar.as_ref().is_some_and(|bar| {
                                bar.child.pid == pid
                                    && bar.child.running()
                                    && matches!(bar.next, NextToolbar::Idle)
                            })
                    })
                })
                && target.accepts(Target::current())
            {
                focus::lookup(host, pending.pid, target, pending.until);
            }
            if let Some(ack) = ack {
                let _ = reply.try_send(ack);
            }
        }
        Source::Editor {
            hwnd,
            token,
            action,
        } => {
            let result = match ack {
                Some(Ack::Stored) => Ok(()),
                Some(Ack::Busy) => Err(BUSY),
                Some(Ack::Rejected) => Err("请查看剪贴板的分类、搜索条件或剩余容量"),
                None => Err(UNKNOWN),
            };
            if action == ImageAction::Recognize && result.is_ok() {
                focus::recognize(host, pending.pid, hwnd, token, pending.until);
            } else {
                surface::recognized(hwnd, token, result, false);
            }
        }
    }
}
