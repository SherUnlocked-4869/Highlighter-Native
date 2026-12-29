//! Keep IDs in history order. The view maps each contiguous run of images
//! to visual lines, preserving the item at the top across DPI and width changes.
use super::*;
use gpui::{AnyElement, HighlightStyle, ListOffset, SharedString, StyledText, WeakEntity};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

pub(super) const PAGE: usize = 50;
pub(super) const VIEW: usize = 3 * PAGE;

#[derive(Default)]
pub(super) struct TileJobs {
    waiting: std::collections::VecDeque<usize>,
    busy: bool,
}

pub(super) struct Grid {
    cols: usize,
    height: i32,
    text_height: f32,
    resizing: bool,
    pub(super) stale: bool,
    images: Vec<bool>,
    lines: Vec<Range<usize>>,
    line: Vec<usize>,
    tops: Vec<f32>,
    labels: RefCell<HashMap<usize, Labels>>,
    language: locale::Language,
}

// Only materialized rows of this page have labels. Avoid timezone conversion,
// case folding and rebuilding metadata on each mouse move and resize frame.
struct Labels {
    description: SharedString,
    preview: SharedString,
    hit: Option<Range<usize>>,
}
impl Labels {
    fn new(item: &Item, image: bool, query: &str, scan: &search::Scan) -> Self {
        let description = if image {
            item.image_label(false)
        } else {
            item.text_label(true)
        };
        let hit = if image || query.trim().is_empty() {
            None
        } else {
            let query = query.trim().to_lowercase();
            match &item.content {
                Content::Text(text) => Hit::find(text, &query),
                Content::Files(paths) => Hit::find(&item.preview, &query)
                    .or_else(|| paths.iter().find_map(|path| Hit::find(path, &query))),
                Content::Saved(_) => scan
                    .hit(item.id)
                    .cloned()
                    .or_else(|| Hit::find(&item.preview, &query)),
                _ => None,
            }
        };
        let (preview, hit) = match hit {
            Some(found) => (found.fragment, Some(found.hit)),
            None => (item.preview.to_string().into(), None),
        };
        Self {
            description: description.into(),
            preview,
            hit,
        }
    }
    fn snippet(&self, p: Palette) -> StyledText {
        let Some(hit) = &self.hit else {
            return StyledText::new(self.preview.clone());
        };
        StyledText::new(self.preview.clone()).with_highlights([(hit.clone(), Hit::style(p))])
    }
}

#[derive(Clone)]
pub(super) struct Hit {
    fragment: SharedString,
    hit: Range<usize>,
}

impl Hit {
    pub(super) fn style(p: Palette) -> HighlightStyle {
        HighlightStyle {
            background_color: Some(p.soft.into()),
            color: Some(p.on_soft.into()),
            ..Default::default()
        }
    }

    // Fold once per original. Rows only need the first result, whereas a
    // detail can request more without re-scanning the prefix for every hit.
    pub(super) fn ranges<'a>(
        text: &'a str,
        query: &'a str,
    ) -> impl Iterator<Item = Range<usize>> + 'a {
        let folded = (!history::verbatim_query(query)).then(|| text.to_lowercase());
        let direct = folded.is_none() || text.is_ascii();
        let mut chars = text.char_indices();
        let mut offset = 0usize;
        std::iter::from_fn(move || {
            if query.is_empty() {
                return None;
            }
            let haystack = folded.as_deref().unwrap_or(text);
            let start = offset + haystack.get(offset..)?.find(query)?;
            let end = start + query.len();
            if direct {
                offset = end;
                return Some(start..end);
            }
            // Lowercase expansion can change the UTF-8 length (for example
            // İ). Consume whole source characters, so ranges never overlap.
            let mut first = 0;
            for (i, c) in chars.by_ref() {
                if offset <= start {
                    first = i;
                }
                offset += c.to_lowercase().map(char::len_utf8).sum::<usize>();
                if offset >= end {
                    return Some(first..i + c.len_utf8());
                }
            }
            None
        })
    }

    pub(super) fn find(text: &str, query: &str) -> Option<Self> {
        let Range { start, end } = Self::ranges(text, query).next()?;
        // Keep the original one-line whitespace treatment. Compute highlight
        // boundaries from the displayed bytes, not the uncollapsed source.
        fn inline(out: &mut String, chars: impl Iterator<Item = char>, mut space: bool) {
            for c in chars {
                if c.is_control() || c.is_whitespace() {
                    if !space {
                        out.push(' ');
                    }
                    space = true;
                } else {
                    out.push(c);
                    space = false;
                }
            }
        }
        let from = text[..start]
            .char_indices()
            .rev()
            .nth(13)
            .map_or(0, |(i, _)| i);
        let mut fragment = if from > 0 {
            String::from("…")
        } else {
            String::new()
        };
        inline(&mut fragment, text[from..start].chars(), from != 0);
        let begin = fragment.len();
        let mut matched = text[start..end].chars();
        inline(&mut fragment, matched.by_ref().take(96), false);
        let finish = fragment.len();
        let mut tail = text[end..].chars();
        if matched.next().is_some() {
            fragment.push('…');
        }
        inline(&mut fragment, tail.by_ref().take(48), false);
        if tail.next().is_some() {
            if fragment.ends_with(' ') {
                fragment.pop();
            }
            fragment.push('…');
        }
        Some(Self {
            fragment: fragment.into(),
            hit: begin..finish,
        })
    }
}

impl Grid {
    fn geometry(w: &Window) -> (usize, i32) {
        let dpi = w.scale_factor();
        let height = if dpi >= 2.5 {
            64
        } else if dpi >= 2.25 {
            80
        } else {
            92
        };
        let available = (f32::from(w.viewport_size().width) - 29.).max(1.);
        let tile = |cols: usize| (available + 8.) / cols as f32 - 8.;
        let mut cols = (((available + 8.) / 118.).round() as usize).clamp(1, 12);
        while cols < 12 && tile(cols).max(height as f32) * dpi > 240. && tile(cols + 1) >= 72. {
            cols += 1;
        }
        (cols, height)
    }
    pub(super) fn new(w: &Window) -> Self {
        let (cols, height) = Self::geometry(w);
        Self {
            cols,
            height,
            text_height: 64.,
            resizing: false,
            stale: false,
            images: Vec::new(),
            lines: Vec::new(),
            line: Vec::new(),
            tops: Vec::new(),
            labels: RefCell::default(),
            language: locale::current(),
        }
    }
    pub(super) fn len(&self) -> usize {
        self.lines.len()
    }
    pub(super) fn line_of(&self, index: usize) -> usize {
        self.line.get(index).copied().unwrap_or(0)
    }
    pub(super) fn clear_labels(&mut self) {
        self.labels.get_mut().clear();
    }
    pub(super) fn refresh_language(&mut self) {
        let language = locale::current();
        if language != self.language {
            self.language = language;
            self.clear_labels();
        }
    }
    pub(super) fn invalidate_label(&mut self, id: usize) {
        self.labels.get_mut().remove(&id);
    }
}

impl Panel {
    pub(super) fn line_tiles(&self, line: usize) -> Vec<usize> {
        let Some(range) = self.grid.lines.get(line) else {
            return Vec::new();
        };
        range
            .clone()
            .filter_map(|index| {
                let id = *self.rows.get(index)?;
                self.history.get(id)?.tile_request().map(|_| id)
            })
            .collect()
    }

    // The virtual list requests only lines it actually draws. A single job
    // reads up to four tiles in order. Never queue originals or pin a view.
    pub(super) fn request_tiles(&mut self, ids: Vec<usize>, cx: &mut Context<Self>) {
        if self.parked
            || self.grid.resizing
            || self.preview
                && self
                    .selected
                    .and_then(|id| self.history.get(id))
                    .is_some_and(|v| v.content.image())
        {
            self.tile_jobs.waiting.clear();
            return;
        }
        for id in ids {
            if self.rows.contains(&id)
                && !self.tile_jobs.waiting.contains(&id)
                && self.tile_jobs.waiting.len() < VIEW
            {
                self.tile_jobs.waiting.push_back(id);
            }
        }
        if self.tile_jobs.busy {
            return;
        }
        let mut batch = Vec::new();
        while batch.len() < 4 {
            let Some(id) = self.tile_jobs.waiting.pop_front() else {
                break;
            };
            if self.rows.contains(&id)
                && let Some((photo, edge)) = self.history.get(id).and_then(Item::tile_request)
            {
                batch.push((id, photo, edge));
            }
        }
        if batch.is_empty() {
            return;
        }
        self.tile_jobs.busy = true;
        cx.spawn(async move |this, cx| {
            let images = cx
                .background_spawn(async move {
                    batch
                        .into_iter()
                        .map(|(id, photo, edge)| (id, edge, photo.tile(edge)))
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.tile_jobs.busy = false;
                if !this.parked {
                    for (id, edge, image) in images {
                        if this.rows.contains(&id) {
                            this.history.accept_tile(id, edge, image);
                        }
                    }
                    cx.notify();
                }
                this.request_tiles(Vec::new(), cx);
            });
        })
        .detach();
    }

    pub(super) fn history_list(cx: &Context<Self>) -> ListState {
        let list = ListState::new(0, ListAlignment::Top, px(128.));
        let panel = cx.entity().downgrade();
        list.set_scroll_handler(move |event, _, cx| {
            if panel.upgrade().is_some_and(|v| v.read(cx).menu.is_some()) {
                let weak = panel.clone();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.menu = None;
                        cx.notify();
                    });
                });
            }
            if !event.is_scrolled {
                return;
            }
            let panel = panel.clone();
            let Some(view) = panel.upgrade() else { return };
            let current = view.read(cx);
            if current.grid.stale || (!current.more && current.limit <= current.rows.len()) {
                return;
            }
            let revision = current.intent;
            // GPUI 0.3 reports the range before applying this wheel delta.
            // Read the new position after ListState releases its borrow, so
            // reaching an edge in a single scroll doesn't need another tick.
            cx.defer(move |cx| {
                let _ = panel.update(cx, |this, cx| {
                    if this.intent != revision || this.grid.len() == 0 {
                        return;
                    }
                    let top = this.list.logical_scroll_top();
                    let height = this.list.viewport_bounds().size.height;
                    let tops = &this.grid.tops;
                    let Some(&y) = tops.get(top.item_ix) else {
                        return;
                    };
                    let at_top = top.item_ix == 0 && top.offset_in_item <= px(1.);
                    // The last line may not be measured yet. This grid also
                    // knows the heights of the virtual rows outside the view.
                    let at_end =
                        px(tops[this.grid.len()] - y) <= top.offset_in_item + height + px(1.);
                    if height > px(0.) && at_top != at_end {
                        this.turn_page(at_end, cx);
                    }
                });
            });
        });
        list
    }
    pub(super) fn more_rows(&mut self, cx: &mut Context<Self>) {
        self.turn_page(true, cx);
    }
    fn can_page(&self, forward: bool) -> bool {
        if self.grid.stale {
            false
        } else if forward {
            self.more
        } else {
            self.limit > self.rows.len()
        }
    }
    fn turn_page(&mut self, forward: bool, cx: &mut Context<Self>) -> bool {
        if !self.can_page(forward)
            || self.parked
            || self.rows.is_empty()
            || self.preview
            || self.confirming
            || self.publishing
            || self.pending_copy.is_some()
            || !self.search_ready(cx)
        {
            return false;
        }
        let mut top = self.item_anchor();
        let (rows, _) =
            self.history
                .filter_in(&self.scope, &self.query, self.category, self.pinned_only, |id| {
                    self.scan.matches(id)
                });
        let old_start = self.limit.saturating_sub(self.rows.len());
        if rows.get(old_start..self.limit) != Some(self.rows.as_slice()) {
            if self.recent.is_some() {
                // Keep the frozen list until the user accepts new results.
                // Repeated wheel ticks must not re-filter a stale window.
                self.grid.stale = true;
                self.more = false;
                cx.notify();
            } else {
                self.refresh(None, cx);
            }
            return false;
        }
        // Keep three pages in either direction. A short last page must
        // still be able to reach the very first entry on a reverse scroll.
        self.limit = if forward {
            (self.limit + PAGE).min(rows.len())
        } else {
            (old_start.saturating_sub(PAGE) + VIEW).min(rows.len())
        };
        self.more = rows.len() > self.limit;
        let start = self.limit.saturating_sub(VIEW);
        // Mixed tiles may straddle the trimmed prefix. The first surviving
        // cell shares the old row's vertical offset even if columns shift.
        top.item_ix = (old_start + top.item_ix)
            .saturating_sub(start)
            .min(self.limit - start - 1);
        self.rows = Rc::new(rows[start..self.limit].to_vec());
        if self.selected.is_some_and(|id| !self.rows.contains(&id)) {
            self.selected = None;
            self.sync_preview(cx);
        }
        self.invalidate_intent();
        self.reset_grid();
        self.scroll_anchor(top);
        self.page_fragments(cx);
        cx.notify();
        true
    }

    // Keyboard navigation does not emit ListScrollEvent. Move the bounded
    // window before resolving the next row, preserving the selection by ID
    // across tile regrouping. A stale cursor cannot retarget the key press.
    pub(super) fn move_in_grid(&mut self, step: isize, vertical: bool, cx: &mut Context<Self>) {
        if self.can_page(step > 0)
            && let Some(index) = self.rows.iter().position(|id| Some(*id) == self.selected)
        {
            let (at, len) = if vertical {
                (self.grid.line_of(index), self.grid.len())
            } else {
                (index, self.rows.len())
            };
            if at.checked_add_signed(step).is_none_or(|i| i >= len)
                && !self.preview
                && (!self.turn_page(step > 0, cx) || self.selected.is_none())
            {
                return;
            }
        }
        let delta = if vertical {
            self.vertical_step(step)
        } else {
            step
        };
        self.move_by(delta, cx);
    }
    pub(super) fn item_anchor(&self) -> ListOffset {
        let top = self.list.logical_scroll_top();
        ListOffset {
            item_ix: self
                .grid
                .lines
                .get(top.item_ix)
                .map_or(0, |line| line.start),
            ..top
        }
    }
    pub(super) fn scroll_anchor(&self, anchor: ListOffset) {
        let item_ix = self.grid.line_of(anchor.item_ix);
        // A removed photo can leave a shorter text line at the same spot.
        // Keep its first surviving pixel inside the viewport.
        let offset = self
            .grid
            .tops
            .get(item_ix..=item_ix + 1)
            .map_or(px(0.), |y| {
                anchor
                    .offset_in_item
                    .clamp(px(0.), px((y[1] - y[0] - 1.).max(0.)))
            });
        self.list.scroll_to(ListOffset {
            item_ix,
            offset_in_item: offset,
        });
    }
    pub(super) fn resize_grid(&mut self, w: &Window, resizing: bool) {
        self.grid.resizing = resizing;
        if resizing {
            self.tile_jobs.waiting.clear();
            return;
        }
        let (cols, height) = Grid::geometry(w);
        // Like the original panel, compact mode changes text density only.
        let text_height = if self.nav.palette.compact { 52. } else { 64. };
        if cols != self.grid.cols
            || height != self.grid.height
            || text_height != self.grid.text_height
        {
            let anchor = self.item_anchor();
            self.grid.cols = cols;
            self.grid.height = height;
            self.grid.text_height = text_height;
            self.layout_grid();
            if !self.rows.is_empty() {
                self.scroll_anchor(anchor);
            }
        }
    }
    pub(super) fn reset_grid(&mut self) {
        self.tile_jobs.waiting.clear();
        self.history.trim_grid(&self.rows);
        self.grid.clear_labels();
        self.grid.images.clear();
        self.grid.images.extend(self.rows.iter().map(|id| {
            self.history
                .get(*id)
                .is_some_and(|item| item.thumbnail.is_some())
        }));
        self.layout_grid();
    }
    pub(super) fn wait_for_search(&mut self) {
        // Keep existing thumbnails during the short search debounce. No old
        // hitboxes or row offsets may remain actionable while the list is empty.
        self.tile_jobs.waiting.clear();
        self.rows = Rc::default();
        self.grid.images.clear();
        self.grid.clear_labels();
        self.layout_grid();
    }
    // The page did not change on resize. Repack its existing image flags only,
    // preserving thumbnails, search fragments and the first visible entry.
    fn layout_grid(&mut self) {
        self.grid.lines.clear();
        self.grid.line.clear();
        self.grid.tops.clear();
        let mut y = 0.;
        let mut previous_image = false;
        let mut i = 0;
        while i < self.rows.len() {
            let start = i;
            let image = self.image_at(i);
            self.grid.tops.push(y);
            if image {
                while i - start < self.grid.cols && self.image_at(i) {
                    i += 1;
                }
                if start > 0 && !previous_image {
                    y += 8.;
                }
                y += self.grid.height as f32;
                if i < self.rows.len() {
                    y += 8.;
                }
            } else {
                i += 1;
                y += self.grid.text_height;
            }
            previous_image = image;
            self.grid.line.resize(i, self.grid.lines.len());
            self.grid.lines.push(start..i);
        }
        self.grid.tops.push(y);
        self.list.reset(self.grid.len());
    }
    pub(super) fn center_selection(&self, index: usize) {
        let line = self.grid.line_of(index);
        let tops = &self.grid.tops;
        if line + 1 >= tops.len() {
            return;
        }
        let available = f32::from(self.list.viewport_bounds().size.height);
        let max = (tops[tops.len() - 1] - available).max(0.);
        let top = ((tops[line] + tops[line + 1] - available) * 0.5).clamp(0., max);
        let item_ix = tops
            .partition_point(|y| *y <= top)
            .saturating_sub(1)
            .min(self.grid.len() - 1);
        self.list.scroll_to(ListOffset {
            item_ix,
            offset_in_item: px(top - tops[item_ix]),
        });
    }
    // ListState may have discarded all measured items on a page change.
    // Leave a visible selection in place, otherwise use our line geometry.
    pub(super) fn reveal_selection(&self) {
        let Some(index) = self.rows.iter().position(|id| Some(*id) == self.selected) else {
            return;
        };
        let line = self.grid.line_of(index);
        let tops = &self.grid.tops;
        let offset = self.list.logical_scroll_top();
        let top = tops[offset.item_ix] + f32::from(offset.offset_in_item);
        let detail = self.detail_id().is_some();
        let visible = f32::from(self.list.viewport_bounds().size.height)
            * if detail { 1. - sheet::MAX_HEIGHT } else { 1. };
        if tops[line] >= top && tops[line + 1] <= top + visible {
            return;
        }
        if detail || visible <= 0. {
            self.scroll_anchor(ListOffset {
                item_ix: index,
                ..Default::default()
            });
        } else {
            self.center_selection(index);
        }
    }
    fn image_at(&self, index: usize) -> bool {
        self.grid.images.get(index).copied().unwrap_or(false)
    }
    fn vertical_step(&self, step: isize) -> isize {
        let Some(index) = self.rows.iter().position(|id| Some(*id) == self.selected) else {
            return step.signum();
        };
        let line = self.grid.line_of(index);
        let Some(current) = self.grid.lines.get(line) else {
            return 0;
        };
        let target = line.saturating_add_signed(step).min(self.grid.len() - 1);
        let next = &self.grid.lines[target];
        (next.start + index - current.start).min(next.end - 1) as isize - index as isize
    }
    fn row(&self, item: &Item, index: usize, owner: &WeakEntity<Self>) -> Stateful<Div> {
        let p = self.nav.palette;
        let id = item.id;
        let current = self.selected == Some(id);
        let merging = self.merge.is_some();
        let number = self.merge.as_ref().and_then(|m| m.number(id));
        let weak = owner.clone();
        let image = item.thumbnail.is_some();
        let mut labels = self.grid.labels.borrow_mut();
        let label = labels
            .entry(id)
            .or_insert_with(|| Labels::new(item, image, &self.query, &self.scan));
        let description = label.description.clone();
        let row = div()
            .id((if merging { "merge-choice" } else { "clip" }, id))
            .when(self.changed_id == Some(id), |v| self.changed.row(v, p.accent, 100.))
            .role(Role::ListItem)
            .when(image, |r| r.aria_label(description.clone()))
            .when(!image, |r| {
                r.aria_label(label.preview.clone())
                    .aria_description(if let Some(n) = number {
                        SharedString::from(tr_format!(
                            "合并顺序 {n} · {description}",
                            "Merge position {n} · {description}",
                            "合併順序 {n} · {description}"
                        ))
                    } else if item.pinned {
                        SharedString::from(format!("{} · {description}", tr("已置顶")))
                    } else {
                        description.clone()
                    })
            })
            .aria_position_in_set(index + 1)
            .aria_size_of_set(self.rows.len())
            .aria_selected(if merging { number.is_some() } else { current })
            .when(current, |row| row.aria_active_descendant())
            .flex()
            .items_center()
            .cursor_pointer()
            .overflow_hidden()
            .min_w_0()
            .bg(if current {
                p.hover
            } else if image {
                p.surface
            } else {
                p.background
            })
            .hover(move |s| s.bg(if current || image { p.hover } else { p.surface }))
            .on_click(move |event, w, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.rows.get(index) != Some(&id) || !this.search_ready(cx) {
                        return;
                    }
                    if merging || this.merge.is_some() {
                        if merging && event.click_count() == 1 {
                            this.check_merge(id, w, cx);
                        }
                        return;
                    }
                    if this.preview {
                        this.dismiss_preview(cx);
                    }
                    let double = event.click_count() == 2 && current && this.selected == Some(id);
                    this.invalidate_intent();
                    this.selected = Some(id);
                    if !this.session && this.recent == Some(id) {
                        this.recent = None;
                    }
                    this.confirming = false;
                    w.focus(this.nav.handle(Stop::History), cx);
                    if double && let Some(action) = this.copy_action(false) {
                        this.copy_now(action, CopyMode::Standard, w, cx);
                    }
                    cx.notify();
                });
            });
        if image {
            let failed = item.thumbnail.failed();
            let thumb = if self.grid.resizing {
                item.thumbnail.ready()
            } else {
                item.thumbnail.as_ref()
            }
            .cloned();
            let weak = owner.clone();
            return row
                .debug_selector(|| "clip-image-tile".into())
                .on_mouse_down(MouseButton::Right, move |event, w, cx| {
                    cx.stop_propagation();
                    w.prevent_default();
                    let _ = weak.update(cx, |this, cx| {
                        if this.merge.is_none()
                            && this.rows.get(index) == Some(&id)
                            && this.search_ready(cx)
                            && !this.image_busy
                            && !this.recognition.busy()
                        {
                            if this.preview {
                                this.dismiss_preview(cx);
                            }
                            w.focus(this.nav.handle(Stop::History), cx);
                            this.invalidate_intent();
                            this.selected = Some(id);
                            this.confirming = false;
                            if !this.session && this.recent == Some(id) {
                                this.recent = None
                            }
                            this.menu = Some(images::Menu {
                                position: event.position,
                                id,
                                active: 0,
                            });
                            cx.notify();
                        }
                    });
                })
                .flex_1()
                .relative()
                .h(px(self.grid.height as f32))
                .rounded(p.radius.min(px(8.)))
                .aria_keyshortcuts("Space")
                .tooltip(move |_, cx| {
                    let hint = if failed {
                        "缩略图不可用，按 Space 尝试预览原图"
                    } else {
                        "Space 预览，Space 或 Esc 关闭"
                    };
                    cx.new(move |_| Hint(hint)).into()
                })
                .border_2()
                .border_color(if current { p.accent } else { p.line })
                .justify_center()
                .when(thumb.is_none(), |d| d.bg(p.hover))
                .when(failed, |d| {
                    d.aria_label(format!("{} · {description}", tr("缩略图不可用")))
                        .font_family("Segoe Fluent Icons")
                        .text_size(px(14.))
                        .text_color(p.muted)
                        .child("\u{e711}")
                })
                .when_some(thumb, |r, thumb| {
                    r.child(
                        gpui::img(thumb)
                            .size_full()
                            .object_fit(gpui::ObjectFit::Contain),
                    )
                })
                .when(item.pinned, |r| {
                    r.child(
                        div()
                            .absolute()
                            .top(px(6.))
                            .right(px(6.))
                            .rounded(px(2.))
                            .size(px(6.))
                            .bg(p.accent),
                    )
                });
        }
        let summary = label.snippet(p);
        row.h(px(self.grid.text_height))
            .w_full()
            .relative()
            .px(px(16.))
            .gap(px(12.))
            .border_b_1()
            .border_color(p.line)
            .when(current, |row| {
                row.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(2.))
                        .bg(p.accent),
                )
            })
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .min_w(px(34.))
                    .h(px(22.))
                    .font_family("Consolas")
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(px(8.5))
                    .px(px(5.))
                    .border_1()
                    .border_color(if current { p.divider } else { p.line })
                    .rounded(p.radius.min(px(8.)))
                    .bg(if current { p.panel } else { p.hover })
                    .text_color(p.muted)
                    .when(merging, |v| {
                        v.text_size(px(12.))
                            .border_color(if number.is_some() {
                                p.primary
                            } else {
                                p.outline
                            })
                            .bg(if number.is_some() {
                                p.primary
                            } else {
                                p.surface
                            })
                            .text_color(if number.is_some() {
                                p.on_primary
                            } else {
                                p.muted
                            })
                    })
                    .child(if merging {
                        number.map_or_else(
                            || SharedString::from(" "),
                            |n| SharedString::from(n.to_string()),
                        )
                    } else {
                        SharedString::from(item.stamp())
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(12.8))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_ellipsis()
                            .child(summary),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .font_family("Consolas")
                            .text_size(px(9.5))
                            .text_color(p.muted)
                            .when(item.pinned, |row| {
                                row.child(div().flex_none().text_color(p.accent).child(locale::pick("置顶", "Pinned", "置頂")))
                            })
                            .child(div().min_w_0().text_ellipsis().child(description)),
                    ),
            )
    }
    pub(super) fn render_line(&self, line: usize, owner: &WeakEntity<Self>) -> AnyElement {
        let Some(range) = self.grid.lines.get(line) else {
            return div().into_any_element();
        };
        let image = self.image_at(range.start);
        let mut band = div().w_full().flex().pr(px(9.));
        if image {
            band = band
                .gap(px(8.))
                .pl(px(10.))
                .pr(px(19.))
                .when(range.start > 0 && !self.image_at(range.start - 1), |v| {
                    v.pt(px(8.))
                })
                .when(range.end < self.rows.len(), |v| v.pb(px(8.)));
        }
        for index in range.clone() {
            if let Some(item) = self.history.get(self.rows[index]) {
                band = band.child(self.row(item, index, owner));
            }
        }
        if image {
            for _ in range.len()..self.grid.cols {
                band = band.child(div().flex_1().min_w_0());
            }
        }
        band.into_any_element()
    }
}
