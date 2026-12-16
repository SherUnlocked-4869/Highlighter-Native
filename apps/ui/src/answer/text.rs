//! Selection is expressed in displayed UTF-8 offsets. A turn also keeps the
//! untouched provider text for conversation copies and subsequent requests.
use super::*;
use gpui::{
    Div, HighlightStyle, MouseButton, MouseDownEvent, Pixels, Point, SharedString, StyledText,
    TextLayout,
};
use std::{ops::Range, rc::Rc};
use unicode_segmentation::UnicodeSegmentation;
mod blocks;
mod render;
use blocks::Block;
use render::Region;

#[derive(Default)]
pub(super) struct Document {
    pub(super) text: SharedString,
    spans: Vec<(Range<usize>, HighlightStyle)>,
    links: Vec<(Range<usize>, String)>,
    blocks: Vec<Block>,
    streaming: bool,
}

#[derive(Default)]
struct Markdown {
    text: String,
    spans: Vec<(Range<usize>, HighlightStyle)>,
    links: Vec<(Range<usize>, String)>,
    blocks: Vec<Block>,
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

impl Markdown {
    fn styled(&mut self, text: &str, style: HighlightStyle) {
        let start = self.text.len();
        self.text.push_str(text);
        if !text.is_empty() && style != HighlightStyle::default() {
            self.spans.push((start..self.text.len(), style));
        }
    }

    fn inline(&mut self, mut line: &str, style: HighlightStyle) {
        // Never interpret HTML, images, or URL schemes supplied by the model.
        // A link is opened only on a non-drag click on an http(s) label.
        while let Some(start) = line.find(['*', '`', '[', '~']) {
            self.styled(&line[..start], style);
            line = &line[start..];
            if let Some((name, url, tail)) = markdown_link(line) {
                let start = self.text.len();
                self.styled(
                    name,
                    HighlightStyle {
                        color: Some(rgb(0x1763a4).into()),
                        ..style
                    },
                );
                self.links.push((start..self.text.len(), url.to_owned()));
                line = tail;
                continue;
            }
            let (token, accent) = if line.starts_with("**") {
                (
                    "**",
                    HighlightStyle {
                        font_weight: Some(gpui::FontWeight::BOLD),
                        ..style
                    },
                )
            } else if line.starts_with('*') {
                (
                    "*",
                    HighlightStyle {
                        font_style: Some(gpui::FontStyle::Italic),
                        ..style
                    },
                )
            } else if line.starts_with('`') {
                (
                    "`",
                    HighlightStyle {
                        color: Some(rgb(0x8a3865).into()),
                        background_color: Some(rgb(0xeef2f6).into()),
                        ..style
                    },
                )
            } else if line.starts_with("~~") {
                (
                    "~~",
                    HighlightStyle {
                        strikethrough: Some(gpui::StrikethroughStyle {
                            thickness: px(1.),
                            color: None,
                        }),
                        ..style
                    },
                )
            } else {
                self.styled(&line[..1], style);
                line = &line[1..];
                continue;
            };
            let after = &line[token.len()..];
            if let Some((body, tail)) = after.split_once(token) {
                self.styled(body, accent);
                line = tail;
            } else {
                self.styled(token, style);
                line = after;
            }
        }
        self.styled(line, style);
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
        let md = Markdown::parse(raw);
        Self {
            text: md.text.into(),
            spans: md.spans,
            links: md.links,
            blocks: md.blocks,
            streaming,
        }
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
    click: bool,
    layout: Option<Rc<[Region]>>,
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
        let range = start..end;
        text.get(range.clone()).filter(|s| !s.is_empty())?;
        Some(range)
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
            click: false,
            layout: None,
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
        let (body, layout) = doc.render(selected);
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
                    let mut end = hit;
                    if e.click_count >= 3 {
                        anchor = text[..hit].rfind('\n').map_or(0, |i| i + 1);
                        end = text[hit..].find('\n').map_or(text.len(), |i| hit + i);
                    } else if e.click_count == 2 {
                        if let Some((start, word)) = text
                            .split_word_bound_indices()
                            .find(|(start, s)| *start + s.len() > hit)
                        {
                            anchor = start;
                            end = start + word.len();
                        }
                    } else if e.modifiers.shift
                        && let Some(s) = &this.selection
                        && s.part != Part::All
                    {
                        start = s.part;
                        anchor = s.anchor;
                    }
                    this.selection = Some(Selection {
                        part: start,
                        anchor,
                        end_part: part,
                        end,
                        click: inside && !e.modifiers.shift && e.click_count == 1,
                        layout: (e.click_count == 1).then(|| layout.clone()),
                    });
                    w.focus(&this.focus, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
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
        if !released && (!s.click || end != s.anchor) && self.scroll_selection(s.end_part, pos) {
            cx.notify();
        }
        if end == s.end && !released {
            return;
        }
        if let Some(s) = &mut self.selection {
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
