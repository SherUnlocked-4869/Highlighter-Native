//! Explicit host offers are independent of clipboard listening and publishing.
use super::*;
use async_channel::{Receiver, Sender, bounded};
use platform_win::session::{Ack, ImageAction, Offer, Pipe};
use std::{io, os::windows::io::AsRawHandle, thread};
use windows_sys::Win32::System::IO::CancelSynchronousIo;

enum Arrival {
    Collect(Item, Display),
    Lookup(String),
}

enum Display {
    Text,
    Recognize,
    Background,
}

impl Arrival {
    // The worker owns the wire buffer. Display images are requested only when
    // the panel activates, independently of the original pixels used by OCR.
    fn prepare(offer: Offer) -> Result<Self, &'static str> {
        let (content, open) = match offer {
            Offer::Search(_)
            | Offer::Todo(_)
            | Offer::OpenLink(_)
            | Offer::Answer(..)
            | Offer::ClipboardExplanation(..)
            | Offer::ImageTranslation(_) => {
                return Err("不支持的剪贴板操作");
            }
            Offer::Lookup(query) => return Ok(Self::Lookup(query)),
            Offer::Text(text) => {
                if text.contains('\0') || text.encode_utf16().count() > 32_768 {
                    return Err("划词内容过长或格式异常，未收录");
                }
                (Content::Text(text), Display::Text)
            }
            Offer::Dib(dib) => {
                let action = dib.action();
                let (width, height, pixels) = dib.into_parts();
                let image = formats::Bitmap::from_session_pixels(width, height, pixels)?;
                let open = match action {
                    ImageAction::Collect => Display::Background,
                    ImageAction::Recognize => Display::Recognize,
                };
                (Content::Image(image), open)
            }
        };
        Ok(Self::Collect(Item::new(content)?, open))
    }
}

enum Event {
    Ready(Option<io::Result<history::archive::Loaded>>),
    Offer(Result<Arrival, &'static str>),
    Unavailable,
}

fn receive(events: &Sender<Event>, replies: Receiver<Ack>, persistent: bool) -> io::Result<()> {
    let mut pipe = Pipe::panel(|| {
        let _ = events.try_send(Event::Ready(persistent.then(history::archive::load)));
    })?;
    while !replies.is_closed() {
        let offer = pipe.receive()?;
        if replies.is_closed()
            || events
                .try_send(Event::Offer(Arrival::prepare(offer)))
                .is_err()
        {
            break;
        }
        // One outstanding frame. Only this worker can wait for the UI or pipe.
        let Ok(reply) = replies.recv_blocking() else {
            break;
        };
        if replies.is_closed() {
            break;
        }
        pipe.respond(reply)?;
    }
    Ok(())
}

struct Worker {
    thread: thread::JoinHandle<()>,
    replies: Sender<Ack>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.replies.close();
        // Cancel a blocked read/write on this worker only. Never join on the UI.
        unsafe {
            CancelSynchronousIo(self.thread.as_raw_handle());
        }
    }
}

pub(super) fn start(cx: &mut Context<Panel>, persistent: bool) -> io::Result<Task<()>> {
    let (events, inbox) = bounded(2);
    let (replies, acknowledgments) = bounded(1);
    let thread = thread::Builder::new()
        .name("panel-inbox".into())
        .spawn(move || {
            if let Err(err) = receive(&events, acknowledgments, persistent)
                && !matches!(
                    err.kind(),
                    io::ErrorKind::UnexpectedEof | io::ErrorKind::BrokenPipe
                )
            {
                let _ = events.try_send(Event::Unavailable);
            }
        })?;
    let worker = Worker { thread, replies };
    // Context::spawn supplies a WeakEntity. The panel owns this task, so closing
    // it releases the worker without keeping the panel alive for the next offer.
    Ok(cx.spawn(async move |panel, cx| {
        while let Ok(event) = inbox.recv().await {
            if let Event::Ready(archive) = event {
                let _ = panel.update(cx, |this, cx| {
                    if this.session {
                        if let Some(loaded) = archive {
                            this.attach_archive(loaded, cx);
                        }
                        this.watch_options(cx);
                    }
                });
                continue;
            }
            let Event::Offer(mut incoming) = event else {
                let _ = panel.update(cx, Panel::inbox_disconnected);
                return;
            };
            if let Ok(Arrival::Collect(item, _)) = &mut incoming {
                item.verify_duplicate(&panel, cx).await;
            }
            let Ok(ack) = panel.update(cx, |this, cx| this.accept_offer(incoming, cx)) else {
                break;
            };
            if worker.replies.try_send(ack).is_err() {
                break;
            }
        }
        // The pipe can close before the first Ready event, including EOF
        // during the initial handshake. Never leave the window waiting.
        let _ = panel.update(cx, |this, cx| {
            if this.opening_archive.is_some() {
                this.inbox_disconnected(cx);
            }
        });
    }))
}

impl Panel {
    pub(super) fn inbox_disconnected(&mut self, cx: &mut Context<Self>) {
        self.opening_archive = None;
        self.status = "托盘收录已断开，仍可手动收录";
        cx.notify();
    }

    pub(super) fn attach_archive(
        &mut self,
        loaded: io::Result<history::archive::Loaded>,
        cx: &mut Context<Self>,
    ) {
        self.opening_archive = None;
        self.archive_unavailable = true;
        cx.notify();
        let Ok(history::archive::Loaded(mut history, writer, changes)) = loaded else {
            return;
        };
        if !history.adopt_session(&mut self.history) {
            return;
        }
        self.archive_unavailable = false;
        self.drop_merge();
        self.dismiss_preview(cx);
        self.selected = None;
        self.recent = None;
        self.detail_scroll = None;
        self.scan = search::Scan::default();
        self.history = history;
        let observer = cx.spawn(async move |panel, cx| {
            while changes.recv().await.is_ok() {
                if panel
                    .update(cx, |panel, cx| {
                        if panel.history.collect_failures()
                            || panel
                                .archive
                                .as_ref()
                                .is_some_and(|(writer, _)| writer.isolation_changed(&panel.history))
                        {
                            panel.refresh(panel.selected, cx);
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        self.archive = Some((writer, observer));
        self.refresh(None, cx);
    }

    pub(super) fn retry_archive(&mut self, cx: &mut Context<Self>) {
        if self.repairing || self.managing || self.publishing || self.pending_copy.is_some() {
            return;
        }
        self.repairing = true;
        cx.notify();
        if let Some((writer, _)) = &self.archive {
            let repair = writer.repair(&self.history);
            cx.spawn(async move |panel, cx| {
                let fixed = cx.background_spawn(async move { repair() }).await;
                let _ = panel.update(cx, |this, cx| {
                    this.repairing = false;
                    let restored = this.history.restore(fixed);
                    if restored > 0 {
                        this.status = locale::pick(
                            "已恢复可读取的记录",
                            "Readable items restored",
                            "已恢復可讀取的記錄",
                        );
                    } else if this.history.anomalies() > 0 {
                        this.status = locale::pick(
                            "无法修复，请检查原件和容量",
                            "Check originals and capacity",
                            "無法修復，請檢查原件和容量",
                        );
                    }
                    // Also retry a failed commit even when no original changed.
                    this.refresh(this.selected, cx);
                    cx.notify();
                });
            })
            .detach();
        } else if self.archive_unavailable {
            cx.spawn(async move |panel, cx| {
                let result = cx
                    .background_spawn(async { history::archive::load() })
                    .await;
                let _ = panel.update(cx, |this, cx| {
                    this.repairing = false;
                    this.attach_archive(result, cx);
                });
            })
            .detach();
        } else {
            self.repairing = false;
        }
    }

    fn accept_offer(
        &mut self,
        incoming: Result<Arrival, &'static str>,
        cx: &mut Context<Self>,
    ) -> Ack {
        let background = matches!(
            &incoming,
            Ok(Arrival::Collect(_, Display::Background | Display::Text))
        );
        if self.confirming
            || (self.merge.is_some() && !background)
            || self.reading
            || self.publishing
            || !background
                && self
                    .recognition
                    .current(self.selected, self.preview_revision)
            || self.pending_copy.is_some()
            || !self.search_ready(cx)
        {
            // Preserve the current gesture, confirmation or operation status.
            return Ack::Busy;
        }
        // A search is never stored or transformed into a collection request.
        // It cannot consume a history slot, evict an item or start OCR.
        let stored = match incoming {
            Ok(Arrival::Lookup(text)) => {
                return if self.show_lookup(text, cx) {
                    Ack::Stored
                } else {
                    Ack::Rejected
                };
            }
            Ok(Arrival::Collect(item, open)) => self
                .history
                .insert_visible(
                    item,
                    &self.query,
                    self.category,
                    self.pinned_only,
                    &self.scope,
                )
                .map(|id| (id, open)),
            Err(reason) => Err(reason),
        };
        let (id, open) = match stored {
            Ok(stored) => stored,
            Err(reason) => {
                self.status = reason;
                cx.notify();
                return Ack::Rejected;
            }
        };
        // Collect-only offers never replace the preview or interrupt an
        // in-flight OCR request on an unrelated row, even after deduplication.
        match open {
            Display::Background => {
                self.rebuild(Change::Background(id), cx);
                self.status = "图片已收录，未启动识字";
            }
            Display::Text => {
                let first = self.selected.is_none();
                self.rebuild(Change::Background(id), cx);
                if self.merge.is_none() && first && self.selected.is_some() {
                    self.preview = true;
                }
                self.status = "已收录划词原文";
            }
            Display::Recognize => {
                self.refresh(Some(id), cx);
                self.preview = true;
                if !self.parked
                    && let Some(request) = self.visible_preview()
                {
                    self.request_preview(request, cx);
                }
                self.status = "图片已收录。如原窗口已隐藏，可从托盘或 F1 恢复";
                self.recognize(id, cx);
                if self.sheet.ocr.is_none()
                    && !self.recognition.current(Some(id), self.preview_revision)
                {
                    self.status = "图片已收录，本机识字未启动";
                }
            }
        }
        Ack::Stored
    }
}
