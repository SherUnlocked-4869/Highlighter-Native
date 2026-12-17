//! Selection is expressed in displayed UTF-8 offsets. A turn also keeps the
//! untouched provider text for conversation copies and subsequent requests.
use super::*;
use gpui::{
    Div, HighlightStyle, MouseButton, MouseDownEvent, Pixels, Point, SharedString, StyledText,
    TextLayout,
};
use std::{cell::RefCell, ops::Range, rc::Rc, time::Instant};
use unicode_segmentation::UnicodeSegmentation;
mod blocks;
mod render;
use blocks::Block;
use render::Region;

#[derive(Default)]
pub(super) struct Viewport {
    pub(super) width: Pixels,
    height: Pixels,
    scale: f32,
    pub(super) dragging: bool,
}

impl Viewport {
    pub(super) fn update(&mut self, w: &Window) {
        let viewport = w.viewport_size();
        self.dragging = crate::window_frame::resizing(w);
        // Absorb small width changes in the 16 px right inset. The scrollbar,
        // header and composer still follow the window on every frame.
        let delta = viewport.width - self.width;
        if !self.dragging || delta < px(-8.) || delta > px(16.) {
            self.width = viewport.width;
        }
        self.height = viewport.height;
        self.scale = w.scale_factor();
    }
}

#[derive(Default)]
pub(super) struct Document {
    pub(super) text: SharedString,
    spans: Vec<(Range<usize>, Inline)>,
    links: Vec<(Range<usize>, String)>,
    blocks: Vec<Block>,
    streaming: bool,
    stable: Boundary,
    pub(super) horizontal: Vec<ScrollHandle>,
    frame: RefCell<Option<render::Frame>>,
}

// Each offset points past the same complete fragment in the source,
// displayed text and style arrays. No second copy of a streamed reply.
#[derive(Clone, Copy, Default)]
struct Boundary {
    source: usize,
    text: usize,
    spans: usize,
    links: usize,
    blocks: usize,
    cells: usize,
}

#[derive(Default)]
struct Markdown {
    text: String,
    spans: Vec<(Range<usize>, Inline)>,
    links: Vec<(Range<usize>, String)>,
    blocks: Vec<Block>,
    stable: Boundary,
}

fn markdown_link(line: &str) -> Option<(&str, &str, &str)> {
    let label = line.strip_prefix('[')?;
    let split = label[..label.floor_char_boundary(1024)].find("](")?;
    let name = &label[..split];
    if name.is_empty() || name.contains('[') {
        return None;
    }
    let rest = &label[split + 2..];
    let close = rest[..rest.floor_char_boundary(4096)].find(')')?;
    let url = &rest[..close];
    if !(url.starts_with("https://") || url.starts_with("http://"))
        || url.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    Some((name, url, &rest[close + 1..]))
}

#[derive(Clone, Copy)]
enum Inline {
    Link,
    Code,
    Bold,
    Italic,
    Strike,
}

impl Markdown {
    fn styled(&mut self, text: &str, style: Inline) {
        let start = self.text.len();
        self.text.push_str(text);
        if !text.is_empty() {
            self.spans.push((start..self.text.len(), style));
        }
    }

    fn inline(&mut self, mut line: &str) {
        // Never interpret HTML, images, or URL schemes supplied by the model.
        // A link is opened only on a non-drag click on an http(s) label.
        while let Some(start) = line.find(['*', '`', '[', '~']) {
            self.text.push_str(&line[..start]);
            line = &line[start..];
            if let Some((name, url, tail)) = markdown_link(line) {
                let start = self.text.len();
                self.styled(name, Inline::Link);
                self.links.push((start..self.text.len(), url.to_owned()));
                line = tail;
                continue;
            }
            let (token, accent) = if line.starts_with("**") {
                ("**", Inline::Bold)
            } else if line.starts_with('*') {
                ("*", Inline::Italic)
            } else if line.starts_with('`') {
                ("`", Inline::Code)
            } else if line.starts_with("~~") {
                ("~~", Inline::Strike)
            } else {
                self.text.push_str(&line[..1]);
                line = &line[1..];
                continue;
            };
            let after = &line[token.len()..];
            if let Some((body, tail)) = after.split_once(token) {
                self.styled(body, accent);
                line = tail;
            } else {
                self.text.push_str(token);
                line = after;
            }
        }
        self.text.push_str(line);
    }
}

impl Document {
    pub(super) fn plain(text: String) -> Self {
        Self {
            text: text.into(),
            ..Default::default()
        }
    }

    pub(super) fn has_content(&self) -> bool {
        !self.text.is_empty() || !self.blocks.is_empty()
    }

    pub(super) fn markdown(raw: &str, streaming: bool) -> Self {
        let mut doc = Self::default();
        doc.update_markdown(raw, streaming);
        doc
    }

    pub(super) fn update_markdown(&mut self, raw: &str, streaming: bool) {
        // During streaming the caller only appends deltas. The final text
        // may replace earlier content, so always reparse it from scratch.
        let stable = if streaming && self.streaming {
            self.stable
        } else {
            Boundary::default()
        };
        let mut md = Markdown {
            text: String::with_capacity(raw.len()),
            spans: std::mem::take(&mut self.spans),
            links: std::mem::take(&mut self.links),
            blocks: std::mem::take(&mut self.blocks),
            stable,
        };
        md.text.push_str(&self.text[..stable.text]);
        md.spans.truncate(stable.spans);
        md.links.truncate(stable.links);
        md.blocks.truncate(stable.blocks);
        let md = Markdown::parse(md, raw);
        let frame = self
            .frame
            .take()
            .filter(|_| stable.text != 0)
            .map(|mut frame| {
                frame.keep_prefix(stable.text, self.text.len());
                frame
            });
        // Keep an in-progress pan on the same code block as the reply grows.
        let mut horizontal = std::mem::take(&mut self.horizontal);
        let count = md
            .blocks
            .iter()
            .filter(|block| matches!(block, Block::Code(_) | Block::Table { .. }))
            .count();
        horizontal.resize_with(count, ScrollHandle::new);
        *self = Self {
            text: md.text.into(),
            spans: md.spans,
            links: md.links,
            blocks: md.blocks,
            streaming,
            stable: md.stable,
            horizontal,
            frame: RefCell::new(frame),
        };
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    Source,
    Question(usize),
    Detail(usize),
    Result(usize),
    All,
}

impl Part {
    fn order(self) -> usize {
        match self {
            Self::Source => 0,
            Self::Question(i) => 3 * i + 1,
            Self::Detail(i) => 3 * i + 2,
            Self::Result(i) => 3 * i + 3,
            Self::All => usize::MAX,
        }
    }
}

pub(super) struct Selection {
    part: Part,
    anchor: usize,
    end_part: Part,
    end: usize,
    unit: Unit,
    click: bool,
    layout: Option<Rc<[Region]>>,
    edge: Option<Edge>,
}

#[derive(Clone, Copy)]
enum Unit {
    Character,
    Word,
    Paragraph,
}

impl Unit {
    fn span(self, text: &str, at: usize) -> Range<usize> {
        if matches!(self, Self::Character) {
            return at..at;
        }
        let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
        let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
        if matches!(self, Self::Paragraph) || start == end {
            return start..end;
        }
        let offset = (at - start).min(end - start - 1);
        text[start..end]
            .split_word_bound_indices()
            .find(|(i, word)| i + word.len() > offset)
            .map_or(at..at, |(i, word)| start + i..start + i + word.len())
    }
}

struct Edge {
    pointer: Point<Pixels>,
    time: Instant,
    target: Rc<RefCell<Option<Target>>>,
}

struct Target {
    part: Part,
    layout: Rc<[Region]>,
    position: Point<Pixels>,
    distance: Pixels,
}

impl Selection {
    fn range(&self, part: Part, text: &str) -> Option<Range<usize>> {
        if text.is_empty() {
            return None;
        }
        if self.part == Part::All {
            return Some(0..text.len());
        }
        let a = (self.part.order(), self.anchor);
        let b = (self.end_part.order(), self.end);
        let (first, last) = (a.min(b), a.max(b));
        let current = part.order();
        if !(first.0..=last.0).contains(&current) {
            return None;
        }
        let start = if current == first.0 { first.1 } else { 0 };
        let end = if current == last.0 {
            last.1
        } else {
            text.len()
        };
        // Keep both mouse offsets raw while dragging. Rounding only the
        // displayed endpoints also handles reversing direction across turns.
        text.get(start..end)?;
        if start == 0 && end == text.len() {
            return Some(start..end);
        }
        let first_span = self.unit.span(text, start);
        let last_end = if start == end {
            first_span.end
        } else {
            self.unit.span(text, end).end
        };
        (first_span.start < last_end).then_some(first_span.start..last_end)
    }
}

fn offset(layout: &TextLayout, text: &str, pos: Point<Pixels>) -> usize {
    let mut relative = pos - layout.bounds().origin;
    if relative.y < px(0.) {
        return 0;
    }
    let height = layout.line_height();
    let mut base = 0;
    for line in layout.line_layouts() {
        let h = line.size(height).height;
        if relative.y < h {
            let byte = line
                .closest_index_for_position(relative, height)
                .unwrap_or_else(|i| i);
            return text.floor_char_boundary((base + byte).min(text.len()));
        }
        base += line.len() + 1;
        relative.y -= h;
    }
    text.len()
}

impl Answer {
    fn doc(&self, part: Part) -> Option<&Document> {
        match part {
            Part::Source => Some(&self.source),
            Part::Question(i) => self.turns.get(i)?.question.as_ref(),
            Part::Detail(i) => Some(&self.turns.get(i)?.detail),
            Part::Result(i) => Some(&self.turns.get(i)?.answer),
            Part::All => None,
        }
    }

    pub(super) fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selection = Some(Selection {
            part: Part::All,
            anchor: 0,
            end_part: Part::All,
            end: 0,
            unit: Unit::Character,
            click: false,
            layout: None,
            edge: None,
        });
        cx.notify();
    }

    pub(super) fn selected_text(&self) -> Option<String> {
        let selection = self.selection.as_ref()?;
        let parts = std::iter::once(Part::Source).chain(
            (0..self.turns.len())
                .flat_map(|i| [Part::Question(i), Part::Detail(i), Part::Result(i)]),
        );
        let selected: Vec<&str> = parts
            .filter_map(|part| {
                let text = &self.doc(part)?.text;
                text.get(selection.range(part, text)?)
            })
            .collect();
        (!selected.is_empty()).then(|| selected.join("\n\n"))
    }

    pub(super) fn selected_answer(&self) -> Option<&str> {
        let selection = self.selection.as_ref()?;
        let Part::Result(i) = selection.part else {
            return None;
        };
        if selection.end_part != selection.part {
            return None;
        }
        let answer = &self.turns.get(i)?.answer.text;
        let text = answer.get(selection.range(selection.part, answer)?)?.trim();
        (!text.is_empty()).then_some(text)
    }

    pub(super) fn body(&self, part: Part, cx: &Context<Self>) -> Div {
        let Some(doc) = self.doc(part) else {
            return div();
        };
        let selected = self
            .selection
            .as_ref()
            .and_then(|s| s.range(part, &doc.text));
        let (body, layout) = doc.render(selected, &self.flow, self.palette, cx);
        let mut body = body;
        if let Some(edge) = self.selection.as_ref().and_then(|s| s.edge.as_ref()) {
            // Only painted text is eligible. Using the content mask excludes
            // lines clipped inside the source and collapsed reasoning boxes.
            let target = edge.target.clone();
            let pointer = edge.pointer;
            let current = layout.clone();
            body = body.relative().child(
                gpui::canvas(
                    |_, _, _| (),
                    move |bounds, _, w, _| {
                        let visible = bounds.intersect(&w.content_mask().bounds);
                        if current.is_empty()
                            || visible.size.height <= px(0.)
                            || visible.size.width <= px(0.)
                        {
                            return;
                        }
                        let y = pointer.y.clamp(
                            visible.top(),
                            (visible.bottom() - px(0.5)).max(visible.top()),
                        );
                        let distance = (pointer.y - y).abs();
                        let mut nearest = target.borrow_mut();
                        if nearest.as_ref().is_none_or(|item| item.distance > distance) {
                            *nearest = Some(Target {
                                part,
                                layout: current.clone(),
                                position: gpui::point(pointer.x, y),
                                distance,
                            });
                        }
                    },
                )
                .absolute()
                .top(px(0.))
                .left(px(0.))
                .size_full(),
            );
        }
        let dragging = layout.clone();
        let release = layout.clone();
        body.cursor_text()
            .on_mouse_move(cx.listener(move |this, e: &gpui::MouseMoveEvent, w, cx| {
                if e.dragging() && w.is_window_active() {
                    this.drag_over(part, &dragging, e.position, false, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseUpEvent, _, cx| {
                    this.drag_over(part, &release, e.position, true, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                    let Some(doc) = this.doc(part) else { return };
                    let text = &doc.text;
                    let Some((hit, inside)) = render::hit(&layout, text, e.position) else {
                        return;
                    };
                    let mut start = part;
                    let mut anchor = hit;
                    let mut unit = match e.click_count {
                        3.. => Unit::Paragraph,
                        2 => Unit::Word,
                        _ => Unit::Character,
                    };
                    if e.modifiers.shift
                        && e.click_count == 1
                        && let Some(s) = &this.selection
                        && s.part != Part::All
                    {
                        start = s.part;
                        anchor = s.anchor;
                        unit = s.unit;
                    }
                    if !matches!(unit, Unit::Character) {
                        this.follow_stream = false;
                    }
                    this.selection = Some(Selection {
                        part: start,
                        anchor,
                        end_part: part,
                        end: hit,
                        unit,
                        click: inside && !e.modifiers.shift && e.click_count == 1,
                        layout: Some(layout.clone()),
                        edge: None,
                    });
                    w.focus(&this.focus, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
    }

    pub(super) fn stop_drag(&mut self) {
        self.scrollbar = None;
        if let Some(selection) = &mut self.selection {
            selection.layout = None;
            selection.edge = None;
        }
    }

    pub(super) fn prepare_drag(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(edge) = self.selection.as_mut().and_then(|s| s.edge.as_mut()) {
            edge.target = Rc::default();
            cx.on_next_frame(w, Self::drag_frame);
        }
    }

    fn drag_frame(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !w.is_window_active() {
            self.stop_drag();
            return;
        }
        if self.scrollbar.is_some() {
            return;
        }
        let Some(mut edge) = self.selection.as_mut().and_then(|s| s.edge.take()) else {
            return;
        };
        let Some(selection) = self.selection.as_ref().filter(|s| s.layout.is_some()) else {
            return;
        };
        let mut part = selection.end_part;
        if let Some(target) = edge.target.take()
            && let Some(doc) = self.doc(target.part)
            && let Some((end, _)) = render::hit(&target.layout, &doc.text, target.position)
            && let Some(s) = &mut self.selection
        {
            part = target.part;
            if s.end_part != part || s.end != end {
                s.end_part = part;
                s.end = end;
                cx.notify();
            }
            s.layout = Some(target.layout);
        }
        let now = Instant::now();
        let elapsed = now.duration_since(edge.time).as_secs_f32().min(0.05);
        if self.scroll_selection(part, edge.pointer, px((elapsed * 560.).max(1.)))
            && let Some(s) = &mut self.selection
        {
            edge.time = now;
            s.edge = Some(edge);
            cx.notify();
        }
    }

    // Use the layout under the pointer, not an offscreen or stale layout
    // retained from a different turn before a scroll or a streamed update.
    fn drag_over(
        &mut self,
        part: Part,
        layout: &Rc<[Region]>,
        pos: Point<Pixels>,
        released: bool,
        cx: &mut Context<Self>,
    ) {
        if self.scrollbar.is_some() {
            return;
        }
        let Some(s) = self.selection.as_mut().filter(|s| s.layout.is_some()) else {
            return;
        };
        if s.end_part != part {
            s.end_part = part;
            s.click = false;
            self.follow_stream = false;
            cx.notify();
        }
        s.layout = Some(layout.clone());
        self.extend(pos, released, cx);
        cx.stop_propagation();
    }

    pub(super) fn extend(&mut self, pos: Point<Pixels>, released: bool, cx: &mut Context<Self>) {
        if released
            && let Some(s) = &mut self.selection
            && let Some(edge) = s.edge.take()
            && !self.scroll.bounds().contains(&pos)
            && let Some(target) = edge.target.take()
            && let Some(doc) = self.doc(target.part)
            && let Some((end, _)) = render::hit(&target.layout, &doc.text, target.position)
            && let Some(s) = &mut self.selection
        {
            s.end_part = target.part;
            s.end = end;
            s.layout = None;
            cx.notify();
            return;
        }
        let Some(s) = &self.selection else {
            return;
        };
        let Some(layout) = &s.layout else {
            return;
        };
        let Some(doc) = self.doc(s.end_part) else {
            return;
        };
        let Some((end, inside)) = render::hit(layout, &doc.text, pos) else {
            if released && let Some(s) = &mut self.selection {
                s.layout = None;
            }
            return;
        };
        if released
            && s.click
            && end == s.anchor
            && inside
            && let Some((_, link)) = doc.links.iter().find(|(range, _)| range.contains(&end))
        {
            cx.open_url(link);
        }
        let start = !released
            && (!s.click || end != s.anchor)
            && s.edge.is_none()
            && self.scroll_selection(s.end_part, pos, px(6.));
        if !start && s.edge.is_none() && end == s.end && !released {
            return;
        }
        if let Some(s) = &mut self.selection {
            if start {
                s.edge = Some(Edge {
                    pointer: pos,
                    time: Instant::now(),
                    target: Rc::default(),
                });
                self.follow_stream = false;
                s.click = false;
            } else if let Some(edge) = &mut s.edge {
                edge.pointer = pos;
            }
            if end != s.anchor || s.part != s.end_part {
                self.follow_stream = false;
                s.click = false;
            }
            s.end = end;
            if released {
                s.layout = None;
            }
        }
        cx.notify();
    }
}
