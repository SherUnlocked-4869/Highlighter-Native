//! Explicit text-only mode. No paste destination, simulated keys or mutation
//! of existing records is part of a merge.
use super::*;
mod compare;
mod controls;
mod diff;
mod draft;
#[cfg(test)]
mod tests;
pub(super) use draft::LIMIT;
use draft::{Document, Order, POLICY, STALE, Separator};
use std::sync::atomic::{AtomicBool, Ordering};

struct Work(Arc<AtomicBool>);
impl Drop for Work {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

struct Proof {
    document: Arc<Document>,
    target: native::CopyTarget,
    page: usize,
    shown: Rc<Cell<bool>>,
}

pub(super) struct Mode {
    category: Category,
    pinned_only: bool,
    scope: filters::Scope,
    selected: Option<usize>,
    policy: prefs::ClipboardPolicy,
    order: Order,
    work: Option<Work>,
    proof: Option<Proof>,
    comparison: Option<diff::Comparison>,
    error: Option<&'static str>,
}

impl Mode {
    pub(super) fn number(&self, id: usize) -> Option<usize> {
        self.order.number(id)
    }
    pub(super) fn reviewing(&self) -> bool {
        self.proof.is_some() || self.comparison.is_some()
    }
    fn invalidate(&mut self) {
        self.work = None;
        self.proof = None;
        self.comparison = None;
        self.error = None;
    }
    fn same_policy(&self) -> Result<(), &'static str> {
        if panel_policy().as_ref().ok() != Some(&self.policy) {
            return Err(POLICY);
        }
        Ok(())
    }
    pub(super) fn check_comparison(&mut self, history: &History) {
        if self.comparison.is_some() && self.order.verify(history, &self.policy).is_err() {
            self.invalidate();
            self.error = Some(STALE);
        }
    }

    #[cfg(all(test, todo_view_tests))]
    pub(super) fn shown_pair(&self) -> Option<[&str; 2]> {
        let [a, b] = self.comparison.as_ref()?.page()?;
        Some([&a.text, &b.text])
    }
}

enum ResultData {
    Review(Arc<Document>, native::CopyTarget),
    Copy(native::Prepared),
}

impl Panel {
    pub(super) fn begin_merge(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.merge.is_some()
            || self.preview
            || self.parked
            || self.publishing
            || self.managing
            || self.repairing
            || self.image_busy
            || self.file_dialog
            || !self.search_ready(cx)
        {
            return;
        }
        let policy = match panel_policy() {
            Ok(p) => p,
            Err(e) => {
                self.status = e;
                cx.notify();
                return;
            }
        };
        self.merge = Some(Mode {
            category: self.category,
            pinned_only: self.pinned_only,
            scope: std::mem::take(&mut self.scope),
            selected: self.selected,
            policy,
            order: Order::default(),
            work: None,
            proof: None,
            comparison: None,
            error: None,
        });
        self.category = Category::Text;
        self.pinned_only = false;
        self.rebuild(Change::Filter, cx);
        w.focus(self.nav.handle(Stop::History), cx);
    }

    // Also used by a hidden listener, policy changes, archive adoption and
    // focus loss. Release the temporary plaintext even if the panel lives on.
    pub(super) fn drop_merge(&mut self) -> bool {
        let Some(mode) = self.merge.take() else {
            return false;
        };
        self.category = mode.category;
        self.pinned_only = mode.pinned_only;
        self.scope = mode.scope;
        self.selected = mode.selected;
        self.nav.scroll = gpui::ScrollHandle::new();
        self.invalidate_intent();
        true
    }

    fn exit_merge(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.drop_merge() {
            self.refresh(self.selected, cx);
            w.focus(self.nav.handle(Stop::History), cx);
            cx.notify();
        }
    }

    pub(super) fn check_merge(&mut self, id: usize, w: &mut Window, cx: &mut Context<Self>) {
        if !self.search_ready(cx) || !self.rows.contains(&id) {
            return;
        }
        let Some(mode) = self.merge.as_mut() else {
            return;
        };
        if mode.reviewing() || mode.work.is_some() {
            return;
        }
        let Some(item) = self.history.get(id) else {
            return;
        };
        mode.error = mode.order.toggle(item, &mode.policy).err();
        self.selected = Some(id);
        self.invalidate_intent();
        self.reveal_selection();
        w.focus(self.nav.handle(Stop::History), cx);
        cx.notify();
    }

    fn merge_error(&mut self, message: &'static str, cx: &mut Context<Self>) {
        if let Some(mode) = &mut self.merge {
            mode.invalidate();
            mode.error = Some(message);
            self.invalidate_intent();
            cx.notify();
        }
    }

    fn request_merge(&mut self, confirm: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !self.search_ready(cx) || self.publishing || self.parked {
            return;
        }
        if self.session && self.history.expire() {
            self.refresh(self.selected, cx);
        }
        let Some(mode) = self.merge.as_ref() else {
            return;
        };
        if mode.work.is_some()
            || mode.comparison.is_some()
            || confirm != mode.proof.is_some()
            || mode.proof.as_ref().is_some_and(|v| !v.shown.get())
        {
            return;
        }
        let batch = mode
            .same_policy()
            .and_then(|()| mode.order.request(&self.history, &mode.policy));
        let batch = match batch {
            Ok(req) => req,
            Err(e) => return self.merge_error(e, cx),
        };
        if isolated_mode() {
            return self.merge_error("演示模式不写入系统剪贴板", cx);
        }
        let previous = mode.proof.as_ref().map(|p| (p.document.clone(), p.target));
        // Capture owner and sequence at the start of review, never on a
        // delayed mouse-up or after reading the original records again.
        let target = match previous.as_ref() {
            Some((_, target)) => target.verify(w).map(|()| *target),
            None => native::CopyTarget::capture(w),
        };
        let target = match target {
            Ok(v) => v,
            Err(e) => return self.merge_error(e, cx),
        };
        self.invalidate_intent();
        w.focus(self.nav.handle(Stop::History), cx);
        let Some(mode) = &mut self.merge else {
            return;
        };
        let revision = self.intent;
        let stop = Arc::new(AtomicBool::new(false));
        mode.work = Some(Work(stop.clone()));
        mode.error = None;
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            let cancel = stop.clone();
            let result = cx
                .background_spawn(async move {
                    match previous {
                        Some((document, _)) => {
                            document.checked(batch, &cancel).map(ResultData::Copy)
                        }
                        None => batch
                            .read(&cancel)
                            .map(|text| ResultData::Review(Arc::new(Document::new(text)), target)),
                    }
                })
                .await;
            if stop.load(Ordering::Acquire) {
                return;
            }
            let _ = this.update_in(cx, |this, w, cx| {
                if !this
                    .merge
                    .as_ref()
                    .and_then(|mode| mode.work.as_ref())
                    .is_some_and(|job| Arc::ptr_eq(&job.0, &stop))
                {
                    return;
                }
                if confirm && revision != this.intent {
                    this.merge_error(STALE, cx);
                    return;
                }
                if let Err(e) = this.finish_merge(result, target, w, cx) {
                    this.merge_error(e, cx);
                }
            });
        })
        .detach();
    }

    fn finish_merge(
        &mut self,
        result: Result<ResultData, &'static str>,
        target: native::CopyTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.parked
            || self.publishing
            || !self.search_ready(cx)
            || !self.nav.handle(Stop::History).is_focused(w)
        {
            return Err(STALE);
        }
        if self.session && self.history.expire() {
            self.refresh(self.selected, cx);
        }
        let mode = self.merge.as_mut().ok_or(STALE)?;
        mode.work = None;
        mode.same_policy()?;
        mode.order.verify(&self.history, &mode.policy)?;
        target.verify(w)?;
        match result? {
            ResultData::Review(document, target) if mode.proof.is_none() => {
                mode.proof = Some(Proof {
                    document,
                    target,
                    page: 0,
                    shown: Rc::default(),
                });
                self.nav.scroll = gpui::ScrollHandle::new();
                self.invalidate_intent();
                cx.notify();
            }
            ResultData::Copy(payload) if mode.proof.is_some() => {
                // Exclude the joined payload from our own listener. Ask Windows
                // to skip history/sync just as for a private single-item copy.
                let listener = self.recording.as_ref().map(|_| &self.read_access);
                native::publish(payload, &target, w, true, listener)?;
                self.exit_merge(w, cx);
                self.status = "已合并复制，未粘贴";
            }
            _ => return Err(STALE),
        }
        Ok(())
    }
}
