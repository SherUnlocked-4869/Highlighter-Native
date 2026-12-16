//! Keep IDs in history order. The view maps each contiguous run of images
//! to visual lines, preserving the item at the top across DPI and width changes.
use super::*;
use gpui::{AnyElement, ListOffset, WeakEntity};
use std::ops::Range;

pub(super) const PAGE: usize = 50;
pub(super) const VIEW: usize = 3 * PAGE;

#[derive(Default)]
pub(super) struct TileJobs {
    waiting: std::collections::VecDeque<usize>,
    busy: bool,
}

struct PreviewHint;
impl Render for PreviewHint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(9.))
            .py(px(5.))
            .rounded_md()
            .shadow_sm()
            .bg(rgb(0x263440))
            .text_size(px(12.))
            .text_color(rgb(0xffffff))
            .child("Space 预览，Space 或 Esc 关闭")
    }
}

pub(super) struct Grid {
    cols: usize,
    height: i32,
    lines: Vec<Range<usize>>,
    line: Vec<usize>,
}
impl Grid {
    pub(super) fn new(w: &Window) -> Self {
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
        Self {
            cols,
            height,
            lines: Vec::new(),
            line: Vec::new(),
        }
    }
    pub(super) fn len(&self) -> usize {
        self.lines.len()
    }
    pub(super) fn line_of(&self, index: usize) -> usize {
        self.line.get(index).copied().unwrap_or(0)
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
            if !event.is_scrolled || event.visible_range.end < event.count {
                return;
            }
            let panel = panel.clone();
            let Some(view) = panel.upgrade() else { return };
            let current = view.read(cx);
            if !current.more {
                return;
            }
            let revision = current.intent;
            // The ListState is still mutably borrowed by its scroll listener.
            cx.defer(move |cx| {
                let _ = panel.update(cx, |this, cx| {
                    if this.intent != revision || !this.more || this.grid.len() == 0 {
                        return;
                    }
                    if this
                        .list
                        .bounds_for_item(this.grid.len() - 1)
                        .is_some_and(|r| {
                            r.bottom() <= this.list.viewport_bounds().bottom() + px(1.)
                        })
                    {
                        this.more_rows(cx);
                    }
                });
            });
        });
        list
    }
    pub(super) fn more_rows(&mut self, cx: &mut Context<Self>) {
        if !self.more
            || self.preview
            || self.confirming
            || self.publishing
            || self.pending_copy.is_some()
            || !self.search_ready(cx)
        {
            return;
        }
        let mut top = self.item_anchor();
        let (rows, _) = self
            .history
            .filter_view(&self.query, self.category, self.pinned_only);
        let old_start = self.limit.saturating_sub(self.rows.len());
        if rows.get(old_start..self.limit) != Some(self.rows.as_slice()) {
            self.refresh(None, cx);
            return;
        }
        self.limit = (self.limit + PAGE).min(rows.len());
        self.more = rows.len() > self.limit;
        let start = self.limit.saturating_sub(VIEW);
        // Mixed tiles may straddle the trimmed prefix. The first surviving
        // cell shares the old row's vertical offset even if columns shift.
        top.item_ix = top.item_ix.saturating_sub(start - old_start);
        self.rows = Rc::new(rows[start..self.limit].to_vec());
        if self.selected.is_some_and(|id| !self.rows.contains(&id)) {
            self.selected = None;
            self.sync_preview(cx);
        }
        self.invalidate_intent();
        self.reset_grid();
        self.scroll_anchor(top);
        cx.notify();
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
        self.list.scroll_to(ListOffset {
            item_ix: self.grid.line_of(anchor.item_ix),
            ..anchor
        });
    }
    pub(super) fn resize_grid(&mut self, w: &Window) {
        let grid = Grid::new(w);
        if grid.cols != self.grid.cols || grid.height != self.grid.height {
            let anchor = self.item_anchor();
            self.grid = grid;
            self.reset_grid();
            if !self.rows.is_empty() {
                self.scroll_anchor(anchor);
            }
        }
    }
    pub(super) fn reset_grid(&mut self) {
        self.tile_jobs.waiting.clear();
        self.history.trim_grid(&self.rows);
        self.grid.lines.clear();
        self.grid.line.clear();
        let mut i = 0;
        while i < self.rows.len() {
            let start = i;
            if self.image_at(i) {
                while i - start < self.grid.cols && self.image_at(i) {
                    i += 1;
                }
            } else {
                i += 1;
            }
            self.grid.line.resize(i, self.grid.lines.len());
            self.grid.lines.push(start..i);
        }
        self.list.reset(self.grid.len());
    }
    fn image_at(&self, index: usize) -> bool {
        self.rows
            .get(index)
            .and_then(|id| self.history.get(*id))
            .is_some_and(|v| v.thumbnail.is_some())
    }
    pub(super) fn vertical_step(&self, step: isize) -> isize {
        let Some(index) = self.rows.iter().position(|id| Some(*id) == self.selected) else {
            return 0;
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
        let id = item.id;
        let current = self.selected == Some(id);
        let weak = owner.clone();
        let image = item.thumbnail.is_some();
        let description = gpui::SharedString::from(if image {
            item.image_label(false)
        } else {
            item.text_label(true)
        });
        let row = div()
            .id(("clip", id))
            .role(Role::ListItem)
            .when(image, |r| r.aria_label(description.clone()))
            .when(!image, |r| {
                r.aria_label(item.preview.clone())
                    .aria_description(description.clone())
            })
            .aria_position_in_set(index + 1)
            .aria_size_of_set(self.rows.len())
            .aria_selected(current)
            .when(current, |row| row.aria_active_descendant())
            .flex()
            .items_center()
            .cursor_pointer()
            .overflow_hidden()
            .min_w_0()
            .bg(rgb(if current { 0xe3efff } else { 0xffffff }))
            .hover(move |s| s.bg(rgb(if current { 0xdcecff } else { 0xf3f7fb })))
            .on_click(move |event, w, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.rows.get(index) != Some(&id) || !this.search_ready(cx) {
                        return;
                    }
                    if this.preview {
                        this.toggle_preview(cx);
                    }
                    let double = event.click_count() == 2 && current && this.selected == Some(id);
                    this.invalidate_intent();
                    this.selected = Some(id);
                    if this.recent == Some(id) {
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
            let thumb = item.thumbnail.as_ref().cloned();
            let weak = owner.clone();
            return row
                .on_mouse_down(MouseButton::Right, move |event, w, cx| {
                    cx.stop_propagation();
                    w.prevent_default();
                    let _ = weak.update(cx, |this, cx| {
                        if this.rows.get(index) == Some(&id)
                            && this.search_ready(cx)
                            && !this.image_busy
                            && !this.recognition.busy()
                        {
                            if this.preview {
                                this.toggle_preview(cx);
                            }
                            w.focus(this.nav.handle(Stop::History), cx);
                            this.invalidate_intent();
                            this.selected = Some(id);
                            this.confirming = false;
                            if this.recent == Some(id) {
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
                .rounded_md()
                .aria_keyshortcuts("Space")
                .tooltip(|_, cx| cx.new(|_| PreviewHint).into())
                .border_2()
                .border_color(rgb(if current { 0x1759ae } else { 0xdce4ee }))
                .justify_center()
                .when(thumb.is_none(), |d| {
                    d.text_size(px(11.)).text_color(rgb(0x718195)).child(
                        if item.tile_request().is_some() {
                            "…"
                        } else {
                            "无法读取图片"
                        },
                    )
                })
                .when_some(thumb, |r, thumb| r.child(gpui::img(thumb).size_full()))
                .when(item.pinned, |r| {
                    r.child(
                        div()
                            .absolute()
                            .top_1()
                            .right_1()
                            .rounded_full()
                            .size(px(8.))
                            .bg(rgb(0xe5a536)),
                    )
                });
        }
        let summary = self.snippet(item);
        row.h(px(64.))
            .w_full()
            .px(px(16.))
            .gap(px(12.))
            .border_b_1()
            .border_color(rgb(0xe5ebf2))
            .child(
                div()
                    .font_family("Consolas")
                    .text_size(px(10.5))
                    .px(px(6.))
                    .py(px(4.))
                    .rounded_md()
                    .bg(rgb(0xf0f4f8))
                    .text_color(rgb(0x47688a))
                    .child(item.stamp()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(div().text_size(px(13.)).text_ellipsis().child(summary))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_ellipsis()
                            .text_color(rgb(0x576a80))
                            .child(description),
                    ),
            )
    }
    fn snippet(&self, item: &Item) -> String {
        let query = self.query.trim();
        if query.is_empty() || item.preview.contains(query) {
            return item.preview.clone();
        }
        let text = match &item.content {
            Content::Text(t) => t.as_str(),
            Content::Files(list) => list
                .iter()
                .find(|s| s.contains(query))
                .map_or("", String::as_str),
            _ => return item.preview.clone(),
        };
        let Some(pos) = text.find(query) else {
            return item.preview.clone();
        };
        let start = text[..pos]
            .char_indices()
            .rev()
            .nth(17)
            .map_or(0, |(i, _)| i);
        let mut output = if start > 0 {
            String::from("…")
        } else {
            String::new()
        };
        output.extend(
            text[start..]
                .chars()
                .take(110)
                .map(|c| if c.is_control() { ' ' } else { c }),
        );
        output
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
