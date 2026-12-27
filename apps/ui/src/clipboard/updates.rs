//! Reconcile background arrivals by immutable history ID. A row index is
//! only meaningful in the list in which it was observed.
use super::*;
use gpui::ListOffset;

#[derive(Clone, Copy)]
pub(super) enum Change {
    Filter,
    // More confirmed results for the exact same input, never a new selection.
    Progress,
    Select(Option<usize>),
    Jump(usize),
    Background(usize),
    Pin(usize),
    Remove(usize),
}

pub(super) enum ReadOrigin {
    Listener,
    Refresh,
    Manual(u64),
}

impl ReadOrigin {
    pub(super) fn automatic(&self) -> bool {
        matches!(self, Self::Listener | Self::Refresh)
    }

    // A manual collection may select its result only while the initiating
    // interaction is still current. A listener never claims a selection.
    pub(super) fn background(&self, revision: u64, preview: bool) -> bool {
        preview || !matches!(self, Self::Manual(start) if *start == revision)
    }
}

struct Update {
    selected: Option<usize>,
    recent: Option<usize>,
    anchor: ListOffset,
    keep_preview: bool,
}

#[derive(Clone, Copy)]
pub(super) struct RetainedTop {
    id: usize,
    position: ListOffset,
}

impl Change {
    // Filtering, a later slice of results and jumping to a visible ID change
    // only the presentation. Keep the old retry path after a failed save.
    fn check_archive(self, failed: bool) -> bool {
        failed || !matches!(self, Self::Filter | Self::Progress | Self::Jump(_))
    }

    // A deleted item, or an unpinned item in the pinned filter, leaves
    // a gap. Keep the first surviving visible row without selecting it.
    // A new archive search may clear the old grid before it returns.
    fn retained_top(self, panel: &Panel) -> Option<RetainedTop> {
        if matches!(self, Self::Filter) {
            // While typing, several queries may replace one another before
            // any results arrive. The old grid is already empty by then.
            if panel.scan.busy() && panel.rows.is_empty() {
                return panel.scan.retained;
            }
            panel.selected?;
            let position = panel.item_anchor();
            let id = *panel.rows.get(position.item_ix)?;
            return Some(RetainedTop { id, position });
        }
        let removed = match self {
            Self::Remove(id) => id,
            Self::Pin(id) if panel.pinned_only => id,
            _ => return None,
        };
        let position = panel.item_anchor();
        let (above, below) = panel.rows.split_at(position.item_ix.min(panel.rows.len()));
        let id = below.iter().chain(above.iter().rev()).copied().find(|&id| id != removed)?;
        Some(RetainedTop { id, position })
    }

    fn reconcile(
        self,
        old: &[usize],
        rows: &[usize],
        selected: Option<usize>,
        recent: Option<usize>,
        top: ListOffset,
    ) -> Update {
        let position = |id| rows.iter().position(|&row| id == row);
        let previous = selected.filter(|id| rows.contains(id));
        let next = match self {
            Self::Filter | Self::Progress | Self::Select(None) => previous,
            Self::Select(Some(id)) => rows.contains(&id).then_some(id).or(previous),
            // Ctrl+J targets this exact record. An excluded or expired row
            // must not leave an unrelated item armed for the next Enter.
            Self::Jump(id) => rows.contains(&id).then_some(id),
            Self::Background(id) => previous.or_else(|| rows.contains(&id).then_some(id)),
            Self::Pin(id) => previous.filter(|selected| *selected == id),
            Self::Remove(id) => previous.filter(|selected| *selected != id),
        };
        let recent = match self {
            Self::Filter | Self::Select(_) | Self::Jump(_) => None,
            Self::Background(id) if rows.contains(&id) => Some(id),
            _ => recent,
        }
        .filter(|id| Some(*id) != next && rows.contains(id));

        // ListState::reset discards measured heights. Restore by item ID
        // and offset rather than asking the unmeasured list to reveal a row.
        let preserved_top = match self {
            Self::Progress | Self::Background(_) if previous.is_some() || matches!(self, Self::Progress) => old
                .get(top.item_ix)
                .and_then(|&id| position(id))
                .map(|item_ix| ListOffset { item_ix, ..top }),
            _ => None,
        };
        let anchor = preserved_top.unwrap_or_else(|| ListOffset {
            item_ix: if matches!(
                self,
                Self::Filter | Self::Select(None) | Self::Remove(_) | Self::Pin(_)
            ) {
                0
            } else {
                next.and_then(position).unwrap_or(0)
            },
            ..Default::default()
        });
        Update {
            selected: next,
            recent,
            anchor,
            keep_preview: matches!(self, Self::Progress | Self::Background(_) | Self::Pin(_))
                && previous.is_some()
                && next == selected,
        }
    }
}

impl Panel {
    fn persist(&mut self, change: Change, cx: &mut Context<Self>) {
        if self.session {
            capacity::publish(self);
        }
        if let Some((writer, _)) = &mut self.archive
            && change.check_archive(
                self.history.disk.load(std::sync::atomic::Ordering::Relaxed) == usize::MAX,
            )
        {
            writer.queue(&self.history);
        }
        for thumb in self.history.retired.drain(..) {
            cx.drop_image(thumb, None);
        }
    }

    // A notification invalidates the paging cursor, not the user's view.
    // Keep visible IDs in place until Refresh. Expired or evicted rows must
    // disappear immediately and must never be actionable via a stale press.
    pub(super) fn arrival(&mut self, id: usize, before: usize, cx: &mut Context<Self>) {
        self.invalidate_intent();
        if let Some(mode) = &mut self.merge {
            mode.check_comparison(&self.history);
        }
        self.grid.invalidate_label(id);
        self.persist(Change::Background(id), cx);
        if self.parked {
            return;
        }
        if self.scope.refresh() {
            self.rebuild(Change::Filter, cx);
            return;
        }
        let in_scope = self.history.get(id).is_some_and(|item| self.scope.matches(item));
        if !in_scope && self.rows.contains(&id) {
            // A duplicate moved to a different application or time range.
            self.rebuild(Change::Filter, cx);
            return;
        }
        // A read may finish after the user has opened an empty panel. There
        // is no scroll or selection to disturb, and Refresh is unnecessary.
        if in_scope && self.rows.is_empty()
            && self.query.trim().is_empty()
            && (self.category == Category::All
                || self.history.get(id).is_some_and(|item| item.kind() == self.category))
            && !self.pinned_only
            && !self.scan.busy()
        {
            self.show_results(Change::Select(None), None, cx);
            return;
        }
        if before >= self.history.len() && !self.rows.contains(&id) {
            let mut anchor = self.item_anchor();
            let mut valid = Vec::with_capacity(self.rows.len());
            let mut removed = 0;
            for (index, &row) in self.rows.iter().enumerate() {
                if self.history.get(row).is_some() {
                    valid.push(row);
                } else if index < anchor.item_ix {
                    removed += 1;
                }
            }
            if valid.len() != self.rows.len() {
                anchor.item_ix = anchor
                    .item_ix
                    .saturating_sub(removed)
                    .min(valid.len().saturating_sub(1));
                self.rows = Rc::new(valid);
                if self.selected.is_some_and(|row| !self.rows.contains(&row)) {
                    self.selected = None;
                    self.preview = false;
                    self.sync_preview(cx);
                }
                self.reset_grid();
                self.page_fragments(cx);
                if !self.rows.is_empty() {
                    self.scroll_anchor(anchor);
                }
            }
        }
        if in_scope {
            self.recent = Some(id);
        } else if self.recent == Some(id) {
            self.recent = None;
        }
        cx.notify();
    }
    pub(super) fn rebuild(&mut self, change: Change, cx: &mut Context<Self>) {
        self.invalidate_intent();
        if let Some(mode) = &mut self.merge {
            mode.check_comparison(&self.history);
        }
        self.confirming = false;
        self.grid.clear_labels();
        self.persist(change, cx);
        // Hidden sessions still update counts and persist opted-in records.
        // Delay filtering and layout, except for an explicit preview or query.
        if self.parked
            && !self.preview
            && self.query.is_empty()
            && matches!(
                change,
                Change::Background(_) | Change::Filter | Change::Select(None)
            )
        {
            return;
        }
        self.scope.refresh();
        let retained = change.retained_top(self);
        if self.search_saved(change, retained, cx) {
            return;
        }
        self.show_results(change, retained, cx);
    }

    pub(super) fn show_results(
        &mut self,
        change: Change,
        retained: Option<RetainedTop>,
        cx: &mut Context<Self>,
    ) {
        let (matches, counts) =
            self.history
                .filter_in(&self.scope, &self.query, self.category, self.pinned_only, |id| {
                    self.scan.matches(id)
                });
        self.counts = counts;
        let top = self.item_anchor();
        let index_of = |id| matches.iter().position(|&row| row == id);
        let keep = match change {
            Change::Select(id) => id,
            Change::Jump(id) => Some(id),
            Change::Remove(_) => None,
            _ => self.selected,
        }
        .and_then(index_of);
        // Search and chips retain the same record, even outside the first
        // page. If it was filtered out, restart at the top with no selection.
        // A deliberate Refresh still loads the newest page.
        let retained = retained.filter(|_| !matches!(change, Change::Filter) || keep.is_some());
        let mut end = self.limit.max(grid::PAGE);
        if let Some(saved) = retained
            && let Some(index) = index_of(saved.id)
        {
            let span = self.limit.clamp(grid::PAGE, grid::VIEW);
            end = index.saturating_sub(saved.position.item_ix) + span;
        } else if matches!(
            change,
            Change::Filter
                | Change::Select(None)
                | Change::Jump(_)
                | Change::Remove(_)
                | Change::Pin(_)
        ) {
            end = grid::PAGE;
        } else if matches!(change, Change::Background(_)) && self.limit >= grid::VIEW {
            // Keep a scrolled page in place when newer records arrive above it.
            if let Some(index) = self.rows.first().and_then(|id| index_of(*id)) {
                end = index + self.rows.len();
            }
        }
        if let Some(index) = keep
            && (index >= end || index < end.saturating_sub(grid::VIEW))
        {
            end = (index + 1).div_ceil(grid::PAGE) * grid::PAGE;
        }
        self.limit = end.min(matches.len());
        self.grid.stale = false;
        self.more = matches.len() > self.limit;
        let rows = matches[self.limit.saturating_sub(grid::VIEW)..self.limit].to_vec();
        let outside = match change {
            Change::Background(id) if !rows.contains(&id) && index_of(id).is_some() => Some(id),
            Change::Filter | Change::Select(_) | Change::Jump(_) => None,
            _ => self
                .recent
                .filter(|id| !rows.contains(id) && index_of(*id).is_some()),
        };
        let mut update = change.reconcile(&self.rows, &rows, self.selected, self.recent, top);
        if let Some(saved) = retained
            && let Some(item_ix) = rows.iter().position(|&row| row == saved.id)
        {
            update.anchor = ListOffset { item_ix, ..saved.position };
        }
        let keep_detail = matches!(change, Change::Filter | Change::Select(None))
            && self
                .detail_id()
                .is_some_and(|id| update.selected == Some(id));
        if !update.keep_preview && !keep_detail {
            self.dismiss_preview(cx);
        }
        self.selected = update.selected;
        self.recent = if matches!(change, Change::Remove(_) | Change::Pin(_)) {
            None
        } else {
            outside.or(update.recent)
        };
        if rows != *self.rows {
            if !self.parked && matches!(change, Change::Filter | Change::Pin(_) | Change::Remove(_) | Change::Jump(_)) {
                self.changed_id = self.selected.or_else(|| rows.first().copied());
                self.changed.start(cx);
            }
            self.rows = Rc::new(rows);
            self.reset_grid();
        }
        if !self.rows.is_empty() {
            self.scroll_anchor(update.anchor);
            if matches!(change, Change::Filter | Change::Pin(_))
                || matches!(change, Change::Select(None)) && !self.query.trim().is_empty()
            {
                self.reveal_selection();
            }
        }
        if let Change::Jump(id) = change {
            self.status = if self.selected == Some(id) {
                "已定位新收录的条目"
            } else if self.scan.failed() {
                "部分历史暂时无法搜索，记录已保留"
            } else {
                "当前筛选中没有这条新记录"
            };
        }
        if !self.scan.busy() { self.page_fragments(cx); }
        cx.notify();
    }

    pub(super) fn jump_to_recent(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.recent else { return };
        if !self.search_ready(cx) || self.pending_copy.is_some() || self.publishing {
            return;
        }
        // Reconcile even a duplicate already visible on this page: its
        // position may have changed since the frozen list was displayed.
        // Hand focus over now, never from the delayed archive callback.
        w.focus(self.nav.handle(Stop::History), cx);
        self.rebuild(Change::Jump(id), cx);
    }
}

#[test]
fn focused_a_listener_preserves_selection_scroll_and_filter() {
    let top = ListOffset {
        item_ix: 1,
        offset_in_item: px(13.),
    };
    let arrived =
        Change::Background(9).reconcile(&[4, 3, 2, 1], &[4, 9, 3, 2, 1], Some(2), None, top);
    assert_eq!(arrived.selected, Some(2));
    assert_eq!(arrived.recent, Some(9));
    assert!(arrived.keep_preview);
    assert_eq!(arrived.anchor.item_ix, 2);
    assert_eq!(arrived.anchor.offset_in_item, px(13.));
    let hidden = Change::Background(10).reconcile(&[9, 3, 2], &[9, 3, 2], Some(2), Some(9), top);
    assert_eq!(hidden.recent, Some(9));
    assert_eq!(hidden.anchor, top);
    let moved = Change::Background(2).reconcile(&[9, 3, 2], &[2, 9, 3], Some(2), Some(9), top);
    assert_eq!((moved.selected, moved.recent), (Some(2), None));
    let first = Change::Background(3).reconcile(&[], &[3], None, None, top);
    assert_eq!((first.selected, first.recent), (Some(3), None));
    assert!(!first.keep_preview);
    assert!(ReadOrigin::Listener.background(5, false));
    assert!(ReadOrigin::Manual(4).background(5, false));
    assert!(ReadOrigin::Manual(5).background(5, true));
    assert!(!ReadOrigin::Manual(5).background(5, false));
}

#[test]
fn focused_a_remove_and_unpin_do_not_arm_the_neighbor() {
    let update = |action: Change, id, rows: &[usize]| {
        action.reconcile(
            &[4, 3, 2, 1],
            rows,
            Some(id),
            Some(3),
            ListOffset::default(),
        )
    };
    let removed = update(Change::Remove(3), 3, &[4, 2, 1]);
    assert_eq!((removed.selected, removed.recent), (None, None));
    assert_eq!(removed.anchor.item_ix, 0);
    assert!(!removed.keep_preview);
    assert_eq!(update(Change::Remove(3), 2, &[4, 2, 1]).selected, Some(2));
    let unpinned = update(Change::Pin(1), 1, &[4, 3, 2]);
    assert_eq!(unpinned.selected, None);
    assert!(!unpinned.keep_preview);
    let removed_last = update(Change::Remove(1), 1, &[]);
    assert_eq!(removed_last.selected, None);
    assert!(update(Change::Pin(2), 2, &[2, 4, 3, 1]).keep_preview);
}

#[test]
fn progressive_results_keep_selection_preview_action_and_top_by_id() {
    let top = ListOffset { item_ix: 1, offset_in_item: px(11.) };
    let command = CopyAction { row: RowAction { id: 9, revision: 14 }, recognized: None };
    let later = Change::Progress.reconcile(&[10, 9, 8], &[12, 11, 10, 9, 8, 6], Some(9), None, top);
    assert!(later.keep_preview && command.valid(later.selected, 14, None));
    assert_eq!(later.anchor.item_ix, 3);
    assert_eq!(later.anchor.offset_in_item, px(11.));
    let expired = Change::Progress.reconcile(&[10, 9, 8], &[10, 8], Some(9), None, top);
    assert!(expired.selected.is_none());
    assert!(!expired.keep_preview && !command.valid(expired.selected, 14, None));
    let no_selection = Change::Progress.reconcile(&[10, 9, 8], &[11, 10, 9, 8], None, None, top);
    assert_eq!(no_selection.anchor.item_ix, 2);
    assert!(no_selection.selected.is_none());
}

#[test]
fn view_updates_skip_healthy_archive_and_never_suppress_a_retry() {
    for change in [Change::Filter, Change::Progress, Change::Jump(3)] {
        assert!(!change.check_archive(false));
        assert!(change.check_archive(true));
    }
    for change in [
        Change::Background(1),
        Change::Pin(2),
        Change::Remove(3),
        Change::Select(Some(4)),
        Change::Select(None),
    ] {
        assert!(change.check_archive(false) && change.check_archive(true));
    }
}
