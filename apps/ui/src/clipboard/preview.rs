//! One active job per operation. Only IDs are queued, so rapid navigation
//! cannot accumulate work or retain a sequence of source bitmaps.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Request {
    pub(super) id: usize,
    pub(super) revision: u64,
}

#[derive(Default)]
pub(super) struct PreviewWork {
    running: Option<Request>,
    stop: Option<Arc<AtomicBool>>,
    // Retain only the latest requested preview, never another bitmap. A
    // matching OCR request can use the running job without starting another.
    queued: Option<Request>,
}

impl Drop for PreviewWork {
    fn drop(&mut self) {
        self.changed();
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Completion {
    Ignore,
    Display,
    Start(Request),
}

impl PreviewWork {
    pub(super) fn busy(&self) -> bool {
        self.running.is_some()
    }

    pub(super) fn current(&self, id: Option<usize>, revision: u64) -> bool {
        id.is_some_and(|id| {
            let request = Some(Request { id, revision });
            self.queued == request || self.running == request && !self.cancelled()
        })
    }

    pub(super) fn ocr_label(&self, id: usize, revision: u64) -> &'static str {
        if !self.current(Some(id), revision) {
            "本机识字"
        } else if !self.cancelled() && self.running.is_some_and(|job| job.id == id) {
            "正在识别…"
        } else {
            "等待识别…"
        }
    }

    pub(super) fn changed(&mut self) {
        self.queued = None;
        if let Some(stop) = &self.stop {
            stop.store(true, Ordering::Release);
        }
    }

    // Only OCR supports cooperative cancellation. Keep its slot occupied
    // until the worker has actually returned, even after the preview closes.
    pub(super) fn cancel_on_change(&mut self) -> Arc<AtomicBool> {
        let stop = Arc::new(AtomicBool::new(false));
        self.stop = Some(stop.clone());
        stop
    }

    fn cancelled(&self) -> bool {
        self.stop.as_ref().is_some_and(|s| s.load(Ordering::Acquire))
    }

    pub(super) fn start_or_queue(&mut self, request: Request) -> bool {
        if self.busy() {
            if self.running != Some(request) || self.cancelled() {
                self.queued = Some(request);
            }
            return false;
        }
        self.running = Some(request);
        true
    }

    pub(super) fn finish(&mut self, request: Request, visible: Option<Request>) -> Completion {
        if self.running != Some(request) {
            return Completion::Ignore;
        }
        let cancelled = self.cancelled();
        self.stop = None;
        self.running = None;
        let queued = self.queued.take();
        if !cancelled && visible == Some(request) {
            Completion::Display
        } else if let Some(next) = queued.filter(|next| Some(*next) == visible) {
            Completion::Start(next)
        } else {
            Completion::Ignore
        }
    }

    pub(super) fn finish_ocr(&mut self, request: Request, visible: Option<Request>) -> Completion {
        // finish only returns Start for a request made on the exact visible
        // revision. History IDs identify immutable images, so that explicit
        // request can consume this result. Merely reopening is not a request.
        match self.finish(request, visible) {
            Completion::Start(next) if next.id == request.id => Completion::Display,
            completion => completion,
        }
    }
}

impl Panel {
    pub(super) fn visible_preview(&self) -> Option<Request> {
        self.selected.filter(|_| self.preview).map(|id| Request {
            id,
            revision: self.preview_revision,
        })
    }

    pub(super) fn request_preview(&mut self, request: Request, cx: &mut Context<Self>) {
        let Some(item) = self.history.get(request.id).filter(|v| v.content.image()) else {
            return;
        };
        if !self.scaling.start_or_queue(request) {
            return;
        }
        let image = item.content.clone();
        cx.spawn(async move |this, cx| {
            let large = cx
                .background_spawn(async move {
                    image
                        .original()
                        .map(|image| history::scaled(&image, PREVIEW_EDGE))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let visible = this.visible_preview();
                match this.scaling.finish(request, visible) {
                    Completion::Ignore => {}
                    Completion::Start(next) => this.request_preview(next, cx),
                    Completion::Display => {
                        match large {
                            Ok(image) => this.large = Some(image),
                            Err(reason) => this.status = reason,
                        }
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}

#[test]
fn focused_a_ocr_reuses_only_an_explicit_request_for_the_same_visible_image() {
    let first = Request { id: 2, revision: 1 };
    let other = Request { id: 3, revision: 2 };
    let reopened = Request { id: 2, revision: 3 };
    let mut state = PreviewWork::default();

    assert!(state.start_or_queue(first));
    state.changed();
    assert!(!state.start_or_queue(other));
    state.changed();
    assert_eq!(state.ocr_label(2, 3), "本机识字");
    assert!(!state.start_or_queue(reopened));
    assert_eq!(state.ocr_label(2, 3), "正在识别…");
    assert!(state.current(Some(2), 3));
    assert_eq!(state.finish_ocr(first, Some(reopened)), Completion::Display);
    assert!(!state.busy());
    assert!(!state.current(Some(2), 3));

    // No second click, or another change after that click.
    assert!(state.start_or_queue(first));
    state.changed();
    assert_eq!(state.finish_ocr(first, Some(reopened)), Completion::Ignore);
    for visible in [None, Some(other), Some(Request { id: 2, revision: 5 })] {
        assert!(state.start_or_queue(first));
        state.changed();
        assert!(!state.start_or_queue(reopened));
        state.changed();
        assert_eq!(state.finish_ocr(first, visible), Completion::Ignore);
    }

    assert!(state.start_or_queue(first));
    state.changed();
    assert!(!state.start_or_queue(other));
    assert_eq!(state.ocr_label(3, 2), "等待识别…");
    assert_eq!(
        state.finish_ocr(first, Some(other)),
        Completion::Start(other)
    );
}

#[test]
fn tool_batch_preview_and_ocr_only_start_the_latest_visible_request() {
    let mut state = PreviewWork::default();
    let first = Request {
        id: 1,
        revision: 10,
    };
    let second = Request {
        id: 2,
        revision: 11,
    };
    let reopened = Request {
        id: 1,
        revision: 12,
    };
    assert!(state.start_or_queue(first));
    assert_eq!(state.ocr_label(1, 10), "正在识别…");
    assert!(!state.start_or_queue(first));
    state.changed();
    assert!(state.busy());
    assert!(!state.current(Some(2), 11));
    assert_eq!(state.ocr_label(2, 11), "本机识字");
    assert!(!state.start_or_queue(second));
    assert_eq!(state.ocr_label(2, 11), "等待识别…");
    state.changed();
    assert!(!state.current(Some(2), 11));
    assert!(!state.current(Some(1), 12));
    assert!(!state.start_or_queue(reopened));
    assert_eq!(
        state.finish(first, Some(reopened)),
        Completion::Start(reopened)
    );
    assert!(state.start_or_queue(reopened));
    assert_eq!(state.finish(first, Some(reopened)), Completion::Ignore);
    assert!(state.current(Some(1), 12));
    assert_eq!(state.finish(reopened, Some(reopened)), Completion::Display);
    assert!(!state.busy());
    assert!(state.start_or_queue(first));
    assert!(!state.start_or_queue(second));
    state.changed();
    assert_eq!(state.finish(first, None), Completion::Ignore);
    assert!(!state.busy());
}
