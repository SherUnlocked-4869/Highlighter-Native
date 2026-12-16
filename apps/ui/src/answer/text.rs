//! Selection is expressed in displayed UTF-8 offsets. A turn also keeps the
//! untouched provider text for conversation copies and subsequent requests.
use super::*;
use gpui::{
    Div, HighlightStyle, MouseButton, MouseDownEvent, Pixels, Point, SharedString, StyledText,
    TextLayout,
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Default)]
pub(super) struct Document {
    pub(super) text: SharedString,
    spans: Vec<(Range<usize>, HighlightStyle)>,
    links: Vec<(Range<usize>, String)>,
}

#[derive(Default)]
struct Markdown {
    text: String,
    spans: Vec<(Range<usize>, HighlightStyle)>,
    links: Vec<(Range<usize>, String)>,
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

    pub(super) fn markdown(raw: &str, streaming: bool) -> Self {
        let mut md = Markdown::default();
        let mut code = false;
        for mut line in raw.lines() {
            if line.trim_start().starts_with("```") {
                code = !code;
                continue;
            }
            if !md.text.is_empty() {
                md.text.push('\n');
            }
            let mut base = HighlightStyle::default();
            if code {
                base.background_color = Some(rgb(0xeff3f7).into());
                md.styled(line, base);
                continue;
            }
            let heading = line.trim_start_matches('#');
            if (1..=4).contains(&(line.len() - heading.len())) && heading.starts_with(' ') {
                base.font_weight = Some(gpui::FontWeight::SEMIBOLD);
                line = heading.trim_start();
            } else if let Some(body) = line.strip_prefix("> ") {
                base.color = Some(rgb(0x637486).into());
                md.text.push_str("│  ");
                line = body;
            } else if let Some(body) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
                md.text.push_str("  •  ");
                line = body;
            } else if line == "---" {
                line = "───────────────────";
            }
            md.inline(line, base);
        }
        if streaming && !md.text.is_empty() {
            md.styled(
                "▏",
                HighlightStyle {
                    color: Some(rgb(0x155fb0).into()),
                    ..Default::default()
                },
            );
        }
        Self {
            text: md.text.into(),
            spans: md.spans,
            links: md.links,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    Source,
    Question(usize),
    Result(usize),
    All,
}

pub(super) struct Selection {
    part: Part,
    anchor: usize,
    end: usize,
    layout: Option<TextLayout>,
}

impl Selection {
    fn range(&self) -> Range<usize> {
        self.anchor.min(self.end)..self.anchor.max(self.end)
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
            Part::Result(i) => Some(&self.turns.get(i)?.answer),
            Part::All => None,
        }
    }

    pub(super) fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selection = Some(Selection {
            part: Part::All,
            anchor: 0,
            end: 0,
            layout: None,
        });
        cx.notify();
    }

    pub(super) fn selected_text(&self) -> Option<String> {
        let selection = self.selection.as_ref()?;
        if selection.part == Part::All {
            let mut parts: Vec<&str> = vec![&self.source.text];
            for turn in &self.turns {
                if let Some(question) = &turn.question {
                    parts.push(question.text.as_ref());
                }
                parts.push(turn.answer.text.as_ref());
            }
            Some(parts.join("\n\n"))
        } else {
            let range = selection.range();
            if range.is_empty() {
                return None;
            }
            Some(self.doc(selection.part)?.text.get(range)?.to_owned())
        }
    }

    pub(super) fn selected_answer(&self) -> Option<&str> {
        let selection = self.selection.as_ref()?;
        let Part::Result(i) = selection.part else {
            return None;
        };
        let text = self
            .turns
            .get(i)?
            .answer
            .text
            .get(selection.range())?
            .trim();
        (!text.is_empty()).then_some(text)
    }

    pub(super) fn body(&self, part: Part, cx: &Context<Self>) -> Div {
        let Some(doc) = self.doc(part) else {
            return div();
        };
        let selected = self.selection.as_ref().and_then(|s| {
            let range = if s.part == Part::All {
                0..doc.text.len()
            } else if s.part == part {
                s.range()
            } else {
                return None;
            };
            doc.text.get(range.clone()).filter(|s| !s.is_empty())?;
            Some((
                range,
                HighlightStyle {
                    background_color: Some(rgb(0xb6d9ff).into()),
                    ..Default::default()
                },
            ))
        });
        let mut styled = StyledText::new(doc.text.clone());
        if selected.is_some() {
            styled = styled.with_highlights(gpui::combine_highlights(
                doc.spans.iter().cloned(),
                selected,
            ));
        } else if !doc.spans.is_empty() {
            styled = styled.with_highlights(doc.spans.iter().cloned());
        }
        let layout = styled.layout().clone();
        div().cursor_text().child(styled).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                let Some(doc) = this.doc(part) else { return };
                let text = &doc.text;
                let hit = offset(&layout, text, e.position);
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
                    && s.part == part
                {
                    anchor = s.anchor;
                }
                this.selection = Some(Selection {
                    part,
                    anchor,
                    end,
                    layout: (e.click_count == 1).then(|| layout.clone()),
                });
                w.focus(&this.focus, cx);
                cx.stop_propagation();
                cx.notify();
            }),
        )
    }

    pub(super) fn extend(&mut self, pos: Point<Pixels>, released: bool, cx: &mut Context<Self>) {
        let Some(s) = &self.selection else {
            return;
        };
        let Some(layout) = &s.layout else {
            return;
        };
        let Some(doc) = self.doc(s.part) else {
            return;
        };
        let end = offset(layout, &doc.text, pos);
        if released
            && end == s.anchor
            && layout.bounds().contains(&pos)
            && let Some((_, link)) = doc.links.iter().find(|(range, _)| range.contains(&end))
        {
            cx.open_url(link);
        }
        if end == s.end && !released {
            return;
        }
        if let Some(s) = &mut self.selection {
            s.end = end;
            if released {
                s.layout = None;
            }
        }
        cx.notify();
    }
}
