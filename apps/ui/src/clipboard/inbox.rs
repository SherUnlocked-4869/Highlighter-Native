//! Explicit host offers are independent of clipboard listening and publishing.
use super::*;
use async_channel::{Receiver, Sender, bounded};
use platform_win::session::{Ack, Kind, Offer, Pipe};
use std::{io, os::windows::io::AsRawHandle, thread};
use windows_sys::Win32::System::IO::CancelSynchronousIo;

struct Arrival {
    item: Item,
    preview: Option<Arc<gpui::RenderImage>>,
}

impl Arrival {
    // The worker owns the wire buffer. Decode the image and build both display
    // sizes here, before handing the immutable result to the UI thread.
    fn prepare(offer: Offer) -> Result<Self, &'static str> {
        let content = match offer {
            Offer::Text(text) => {
                if text.contains('\0') || text.encode_utf16().count() > 32_768 {
                    return Err("划词内容过长或格式异常，未收录");
                }
                Content::Text(text)
            }
            Offer::Dib(dib) => {
                let (width, height, pixels) = dib.into_parts();
                Content::Image(formats::Bitmap::from_session_pixels(width, height, pixels)?)
            }
        };
        let item = Item::new(content)?;
        let preview = match &item.content {
            Content::Image(image) => Some(history::scaled(image, PREVIEW_EDGE)),
            _ => None,
        };
        Ok(Self { item, preview })
    }
}

enum Event {
    Offer(Result<Arrival, &'static str>),
    Unavailable,
}

fn receive(events: &Sender<Event>, replies: Receiver<Ack>) -> io::Result<()> {
    let mut pipe = Pipe::connect(Kind::Panel)?;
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

pub(super) fn start(cx: &mut Context<Panel>) -> io::Result<Task<()>> {
    let (events, inbox) = bounded(1);
    let (replies, acknowledgments) = bounded(1);
    let thread = thread::Builder::new()
        .name("panel-inbox".into())
        .spawn(move || {
            if let Err(err) = receive(&events, acknowledgments)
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
            let Event::Offer(incoming) = event else {
                let _ = panel.update(cx, |this, cx| {
                    this.status = "托盘收录已断开，仍可手动收录";
                    cx.notify();
                });
                break;
            };
            let Ok(ack) = panel.update(cx, |this, cx| this.accept_offer(incoming, cx)) else {
                break;
            };
            if worker.replies.try_send(ack).is_err() {
                break;
            }
        }
    }))
}

impl Panel {
    fn accept_offer(
        &mut self,
        incoming: Result<Arrival, &'static str>,
        cx: &mut Context<Self>,
    ) -> Ack {
        let search = self.search.read(cx);
        if self.confirming
            || self.reading
            || self.publishing
            || self
                .recognition
                .current(self.selected, self.preview_revision)
            || self.pending_copy.is_some()
            || search.composing()
            || search.query() != self.query
        {
            // Preserve the current gesture, confirmation or operation status.
            return Ack::Busy;
        }
        let stored = incoming.and_then(|arrival| {
            let id = self.history.insert_direct(arrival.item, &self.query)?;
            Ok((id, arrival.preview))
        });
        let (id, preview) = match stored {
            Ok(stored) => stored,
            Err(reason) => {
                self.status = reason;
                cx.notify();
                return Ack::Rejected;
            }
        };
        // Reset stale copy intent, retired display images and previous OCR.
        // This operation does not change the listener, media mode or focus.
        self.refresh(Some(id), cx);
        self.preview = true;
        self.large = preview;
        if self.large.is_some() {
            self.status = "已收录图片，从托盘截图或 F1 恢复原窗口";
            self.recognize(id, cx);
            if !self.recognition.current(Some(id), self.preview_revision) {
                // The item is already committed even if OCR cannot be started.
                self.status = "图片已收录，本机识字未启动";
            }
        } else {
            self.status = "已收录划词原文";
        }
        Ack::Stored
    }
}
