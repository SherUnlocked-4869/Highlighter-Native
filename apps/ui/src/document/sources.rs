//! A region always names its original. Reordering and removing review rows
//! cannot change the identity of a page, even for equal-sized screenshots.
use super::*;

#[derive(Clone)]
pub(super) struct Source {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) pixels: Arc<Vec<u8>>,
}

impl Source {
    pub(super) fn full(&self) -> Rect {
        [0, 0, self.width, self.height]
    }

    pub(super) fn thumbnail(&self, rect: Rect, edge: u32) -> Arc<RenderImage> {
        stage::thumbnail(self.width, self.height, &self.pixels, rect, edge)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Region {
    pub(super) source: usize,
    pub(super) rect: Rect,
}

impl Document {
    pub(super) fn region_label(&self, index: usize) -> String {
        let mut name = format!("{} {}", tr("选区"), index + 1);
        if self.sources.len() > 1 {
            name.push_str(&format!(
                " · {} {}",
                tr("源图"),
                self.regions[index].source + 1
            ));
        }
        name
    }

    fn display_source(&mut self, source: usize, rect: Rect, cx: &mut Context<Self>) {
        self.stop_draw();
        if self.source != source || self.displayed != rect {
            let next = self.sources[source].thumbnail(rect, 1600);
            cx.drop_image(std::mem::replace(&mut self.display, next), None);
            self.source = source;
            self.displayed = rect;
        }
        cx.notify();
    }

    pub(super) fn set_region(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(&Region { source, rect }) = self.regions.get(index) else {
            return;
        };
        self.region = index;
        if self.selected.is_some_and(|id| {
            !self
                .rows
                .iter()
                .any(|row| row.id == id && row.region == index)
        }) {
            self.selected = None;
        }
        let view = if self.review {
            self.sources[source].full()
        } else {
            rect
        };
        self.display_source(source, view, cx);
    }

    fn review_source(&mut self, source: usize, cx: &mut Context<Self>) {
        // The original stays available after its last review row is removed.
        // In that case no row is highlighted until the user draws another.
        self.region = self
            .regions
            .iter()
            .position(|r| r.source == source)
            .unwrap_or(self.regions.len());
        self.display_source(source, self.sources[source].full(), cx);
    }

    pub(super) fn remove_region(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.review || index >= self.regions.len() {
            return;
        }
        self.regions.remove(index);
        if index == self.region {
            self.review_source(self.source, cx);
        } else {
            if index < self.region {
                self.region -= 1;
            }
            self.stop_draw();
            cx.notify();
        }
    }

    pub(super) fn source_picker(&self, cx: &Context<Self>) -> Stateful<Div> {
        let (title, n) = if self.review {
            (tr("源图"), self.source)
        } else {
            (tr("选区"), self.region)
        };
        div()
            .id("pick-source")
            .cursor_pointer()
            .flex_none()
            .px_2()
            .py_1()
            .bg(rgb(PAPER))
            .rounded_sm()
            .child(format!("{title} {} ▾", n + 1))
            .on_click(cx.listener(|this, _, w, cx| {
                let names = if this.review {
                    this.sources
                        .iter()
                        .enumerate()
                        .map(|(index, image)| {
                            format!(
                                "{} {} · {} × {} px",
                                tr("源图"),
                                index + 1,
                                image.width,
                                image.height
                            )
                        })
                        .collect::<Vec<_>>()
                } else {
                    (0..this.regions.len())
                        .map(|index| this.region_label(index))
                        .collect()
                };
                let active = if this.review {
                    this.source
                } else {
                    this.region
                };
                if let Some(i) = home::toolbar::choose(
                    &names.iter().map(String::as_str).collect::<Vec<_>>(),
                    active,
                    w,
                )
                .filter(|&i| i != active && i < names.len())
                {
                    if this.review {
                        this.review_source(i, cx);
                    } else {
                        this.set_region(i, cx);
                        if let Some(index) = this.rows.iter().position(|row| row.region == i) {
                            this.list.scroll_to_reveal_item(index);
                        }
                    }
                }
            }))
    }
}
