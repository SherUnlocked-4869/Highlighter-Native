//! One active job per operation. Only IDs are queued, so rapid navigation
//! cannot accumulate work or retain a sequence of source bitmaps.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Request {
    pub(super) id: usize,
    pub(super) revision: u64,
}

#[derive(Default)]
pub(super) struct PreviewWork {
    running: Option<Request>,
    // Retain only the user's latest choice, never another bitmap.
    queued: Option<Request>,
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
            self.running == request || self.queued == request
        })
    }

    pub(super) fn ocr_label(&self, id: usize, revision: u64) -> &'static str {
        let request = Some(Request { id, revision });
        if self.running == request {
            "正在识别…"
        } else if self.queued == request {
            "等待识别…"
        } else {
            "本机识字"
        }
    }

    pub(super) fn changed(&mut self) {
        self.queued = None;
    }

    pub(super) fn start_or_queue(&mut self, request: Request) -> bool {
        if self.busy() {
            if self.running != Some(request) {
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
        self.running = None;
        let queued = self.queued.take();
        if visible == Some(request) {
            Completion::Display
        } else if let Some(next) = queued.filter(|next| Some(*next) == visible) {
            Completion::Start(next)
        } else {
            Completion::Ignore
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
        let Some(Content::Image(image)) = self.history.get(request.id).map(|v| &v.content) else {
            return;
        };
        if !self.scaling.start_or_queue(request) {
            return;
        }
        let image = image.clone();
        cx.spawn(async move |this, cx| {
            let large = cx
                .background_spawn(async move { history::scaled(&image, PREVIEW_EDGE) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let visible = this.visible_preview();
                match this.scaling.finish(request, visible) {
                    Completion::Ignore => {}
                    Completion::Start(next) => this.request_preview(next, cx),
                    Completion::Display => {
                        this.large = Some(large);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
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
