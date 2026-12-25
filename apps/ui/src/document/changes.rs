use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};

pub(super) fn text_key(text: &str) -> u64 {
    let mut key = DefaultHasher::new();
    text.hash(&mut key);
    key.finish()
}

#[derive(Default)]
pub(super) struct Changes {
    hwnd: Option<usize>,
    generation: u64,
    saved: u64,
    asking: bool,
}

impl Changes {
    pub(super) fn new(w: &Window) -> Self {
        let changes = Self {
            hwnd: home::handle(w).map(|h| h as usize),
            ..Self::default()
        };
        changes.publish(false);
        changes
    }

    pub(super) fn changed(&mut self, exporting: bool) {
        self.generation = self.generation.wrapping_add(1);
        self.publish(exporting);
    }

    pub(super) fn begin_export(&self) -> u64 {
        self.publish(true);
        self.generation
    }

    pub(super) fn complete(&mut self, generation: u64, saved: bool) {
        if saved {
            self.saved = generation;
        }
        self.publish(false);
    }

    fn dirty(&self) -> bool {
        self.generation != self.saved
    }

    fn publish(&self, exporting: bool) {
        platform_win::draft::mark(self.hwnd.map(|h| h as _), self.dirty(), exporting);
    }
}

impl Document {
    pub(super) fn request_close(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.exporting || self.changes.asking {
            return;
        }
        if !self.changes.dirty() {
            self.cancel.store(true, Ordering::Release);
            w.remove_window();
            return;
        }
        let generation = self.changes.generation;
        self.changes.asking = true;
        let answer = w.prompt(
            gpui::PromptLevel::Warning,
            tr("文档有未导出的修改。关闭会丢失这些修改。"),
            None,
            &[tr("返回处理"), tr("放弃并关闭")],
            cx,
        );
        cx.spawn_in(w, async move |this, cx| {
            let discard = matches!(answer.await, Ok(1));
            let _ = this.update_in(cx, |this, w, _| {
                this.changes.asking = false;
                if discard && !this.exporting && generation == this.changes.generation {
                    this.cancel.store(true, Ordering::Release);
                    w.remove_window();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_complete_current_file_clears_changes() {
        let mut edits = Changes::default();
        assert!(!edits.dirty());
        edits.changed(false);
        let snapshot = edits.begin_export();
        edits.complete(snapshot, false);
        assert!(edits.dirty());
        let older = edits.begin_export();
        edits.changed(true);
        edits.complete(older, true);
        assert!(edits.dirty());
        let current = edits.begin_export();
        edits.complete(current, true);
        assert!(!edits.dirty());
    }
}
