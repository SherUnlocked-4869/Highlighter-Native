//! Keep the provider read alive across tab changes. A feature-label read is
//! local to its tab and can be dropped without discarding the provider draft.
use super::*;
#[cfg(all(test, todo_view_tests))]
mod fixture;

enum Source {
    Providers(usize),
    Labels { _task: gpui::Task<()> },
}

type Hit = (&'static str, gpui::ScrollHandle);

pub(super) struct Read {
    source: Source,
    pub(super) hit: Option<Hit>,
    waiting: motion::Waiting,
}

impl Read {
    fn new(source: Source) -> Self {
        Self {
            source,
            hit: None,
            waiting: Default::default(),
        }
    }

    pub(super) fn providers(&self) -> bool {
        matches!(self.source, Source::Providers(_))
    }

    pub(super) fn features(&self) -> bool {
        matches!(self.source, Source::Providers(1) | Source::Labels { .. })
    }

    pub(super) fn placeholder(&mut self, cx: &mut Context<Models>) -> Div {
        let show = self.waiting.visible(true, cx);
        div()
            .h(px(56.))
            .flex()
            .items_center()
            .justify_center()
            .when(show, |d| {
                d.child(note("正在读取模型…").debug_selector(|| "models-waiting".into()))
            })
    }
}

impl Models {
    pub(in crate::home) fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut page = Self::empty(w, cx);
        page.reload(w, cx);
        page
    }

    pub(super) fn reload(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.loading.is_some() {
            return;
        }
        // ai::models returns only masked settings. Never expose the backing
        // store or start a provider request from this read.
        #[cfg(not(all(test, todo_view_tests)))]
        let task = cx.background_spawn(async { ai::models() });
        #[cfg(all(test, todo_view_tests))]
        let task = cx.background_spawn(async { Ok(ModelSettings::default()) });
        self.read_providers(task, w, cx);
    }

    fn read_providers(
        &mut self,
        task: gpui::Task<Result<ModelSettings, String>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_hit();
        self.load_error = None;
        self.loading = Some(Read::new(Source::Providers(0)));
        cx.spawn_in(w, async move |owner, cx| {
            let loaded = task.await;
            let _ = owner.update_in(cx, |page, w, cx| {
                let Some(Read {
                    source: Source::Providers(tab),
                    hit,
                    waiting,
                }) = page.loading.take()
                else {
                    return;
                };
                page.accept(loaded, w, cx);
                page.show(tab, w, cx);
                // Entering Features may need a second read. Keep the initial
                // deadline (and any visible hint) across the handoff.
                if let Some(next) = &mut page.loading {
                    next.waiting = waiting;
                }
                page.resume_hit(hit, w, cx);
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn accept(
        &mut self,
        loaded: Result<ModelSettings, String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match loaded {
            Err(error) => self.load_error = Some(error),
            Ok(settings) => {
                self.saved = settings;
                self.cards = self
                    .saved
                    .providers
                    .iter()
                    .cloned()
                    .map(Card::new)
                    .collect();
                if let Some(card) = self.cards.first_mut() {
                    card.open(w, cx);
                }
            }
        }
    }

    pub(in crate::home) fn show(&mut self, tab: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.picker.close();
        self.clear_hit();
        self.receipt.clear();
        cx.notify();
        if let Some(read) = &mut self.loading {
            match &mut read.source {
                Source::Providers(next) => {
                    *next = tab;
                    return;
                }
                Source::Labels { .. } if tab == 1 => return,
                Source::Labels { .. } => self.loading = None,
            }
        }
        self.features = None;
        self.notice.clear();
        if tab != 1 || self.load_error.is_some() || self.cards.is_empty() {
            return;
        }

        #[cfg(not(all(test, todo_view_tests)))]
        let labels = cx.background_spawn(async { features::labels() });
        #[cfg(all(test, todo_view_tests))]
        let labels = cx.background_spawn(async { Ok(features::builtins()) });
        self.read_labels(labels, w, cx);
    }

    fn read_labels(
        &mut self,
        labels: gpui::Task<Result<Vec<(String, features::Caption)>, String>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task = cx.spawn_in(w, async move |owner, cx| {
            let result = labels.await;
            let _ = owner.update_in(cx, |page, w, cx| {
                let hit = page.loading.take().and_then(|read| read.hit);
                page.notice = result
                    .and_then(|labels| page.open_features(labels, cx))
                    .err()
                    .unwrap_or_default();
                page.resume_hit(hit, w, cx);
            });
        });
        self.loading = Some(Read::new(Source::Labels { _task: task }));
    }

    fn resume_hit(&mut self, hit: Option<Hit>, w: &mut Window, cx: &mut Context<Self>) {
        if let Some((name, scroll)) = hit
            && let Some(hint) = self.locate(name, &scroll, w, cx)
        {
            self.notice = hint.to_owned();
        }
        cx.notify();
    }
}
