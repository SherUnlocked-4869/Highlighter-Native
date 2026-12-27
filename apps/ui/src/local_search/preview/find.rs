//! Find in the rendered prefix only. The current file owns its query, hits
//! and one-shot reveal request, so none survive replacing a preview.
use super::{Context, Preview, PreviewState, Search};
use crate::{input, palette::Palette};
use gpui::{
    Div, Entity, Focusable, HighlightStyle, KeyDownEvent, Role, Stateful, StyledText, Window, div,
    prelude::*, px,
};
use highlighter_host::local_search::JsonLayout;
use platform_win::locale::tr;
use std::{cell::Cell, ops::Range, rc::Rc};

pub(super) const CODE_LINES: usize = 4000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Open,
    Close,
    Next(bool),
    Refresh,
    Edit,
    Pass,
}

fn key_action(open: bool, composing: bool, key: &str, mods: gpui::Modifiers) -> Action {
    if composing {
        return Action::Edit;
    }
    if key == "f" && mods.control && !mods.platform && !mods.alt && !mods.shift {
        return Action::Open;
    }
    if !open {
        return Action::Pass;
    }
    match key {
        "escape" => Action::Close,
        "enter" if !mods.alt && !mods.platform && !mods.control => Action::Next(mods.shift),
        "f5" if mods == gpui::Modifiers::default() => Action::Refresh,
        _ => Action::Edit,
    }
}

fn visible_text(payload: &Preview, pretty: bool) -> &str {
    if pretty && let JsonLayout::Ready(text) = &payload.json {
        return text;
    }
    if payload.kind == "code"
        && let Some((end, _)) = payload.text.match_indices('\n').nth(CODE_LINES - 1)
    {
        return &payload.text[..end];
    }
    &payload.text
}

#[derive(Default)]
struct Hits {
    query: String,
    offsets: Vec<u32>,
    current: usize,
    reveal: Rc<Cell<bool>>,
}

impl Hits {
    fn reset(&mut self, text: &str, query: &str) {
        self.query = query.to_owned();
        self.offsets.clear();
        if !query.is_empty() {
            self.offsets
                .extend(text.match_indices(query).map(|(start, _)| start as u32));
        }
        self.current = 0;
        self.reveal = Rc::new(Cell::new(true));
    }

    fn advance(&mut self, backwards: bool) {
        let n = self.offsets.len();
        if n == 0 {
            return;
        }
        self.current = (self.current + if backwards { n - 1 } else { 1 }) % n;
        self.reveal = Rc::new(Cell::new(true));
    }

    fn selected(&self) -> Option<Range<usize>> {
        let start = *self.offsets.get(self.current)? as usize;
        Some(start..start + self.query.len())
    }
}

pub(super) struct Find {
    input: Entity<input::TextInput>,
    hits: Hits,
}

impl PreviewState {
    fn searchable(&self) -> bool {
        self.payload
            .as_ref()
            .is_some_and(|p| p.ok && matches!(p.kind, "text" | "code" | "json"))
    }

    fn update_hits(&mut self, query: &str) {
        if let (Some(find), Some(payload)) = (&mut self.find, &self.payload) {
            find.hits.reset(visible_text(payload, self.pretty), query);
        }
    }

    pub(super) fn shown(&self) -> &str {
        self.payload
            .as_ref()
            .map_or("", |p| visible_text(p, self.pretty))
    }

    // GPUI measures the wrapped line at the actual window width. A new
    // search, a closed preview or a manual scroll invalidates the reveal.
    pub(super) fn highlighted(&self, row: Div, text: &str, start: usize, p: Palette) -> Div {
        let styled = StyledText::new(text.to_owned());
        let Some((hits, hit)) = self
            .find
            .as_ref()
            .and_then(|f| f.hits.selected().map(|hit| (&f.hits, hit)))
            .filter(|(_, hit)| hit.start >= start && hit.end <= start + text.len())
        else {
            return row.child(styled);
        };
        let range = hit.start - start..hit.end - start;
        let at = range.start;
        let styled = styled.with_highlights([(
            range,
            HighlightStyle {
                background_color: Some(p.primary.into()),
                color: Some(p.on_primary.into()),
                ..Default::default()
            },
        )]);
        let measured = styled.layout().clone();
        let row = row.child(styled);
        if !hits.reveal.get() {
            return row;
        }
        let pending = Rc::downgrade(&hits.reveal);
        let scroll = self.scroll.clone();
        row.on_children_prepainted(move |_, w, _| {
            let Some(flag) = pending.upgrade() else {
                return;
            };
            if !flag.replace(false) {
                return;
            }
            let Some(pos) = measured.position_for_index(at) else {
                return;
            };
            let area = scroll.bounds();
            let height = measured.line_height();
            if pos.y >= area.top() && pos.y + height <= area.bottom() {
                return;
            }
            let before = scroll.offset();
            let mut after = before;
            after.y += area.center().y - pos.y - height * 0.5;
            after.y = after.y.clamp(-scroll.max_offset().y.max(px(0.)), px(0.));
            let scroll = scroll.clone();
            let pending = pending.clone();
            w.on_next_frame(move |w, _| {
                if pending.upgrade().is_some() && scroll.offset() == before {
                    scroll.set_offset(after);
                    w.refresh();
                }
            });
        })
    }
}

impl Search {
    fn open_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.preview.as_mut().filter(|state| state.searchable()) else {
            return;
        };
        if let Some(find) = &state.find {
            find.input
                .update(cx, |input, cx| input.focus_and_select_all(w, cx));
            return;
        }
        let field = input::field(cx, w, "在预览中查找", "查找当前预览", 0, String::new());
        field.update(cx, |input, _| input.compact = true);
        cx.observe(&field, |this, field, cx| {
            let Some(state) = this.preview.as_mut() else {
                return;
            };
            let Some(find) = &state.find else { return };
            if find.input != field {
                return;
            }
            let entry = field.read(cx);
            if !entry.composing() && entry.query() != find.hits.query {
                state.update_hits(entry.query());
                cx.notify();
            }
        })
        .detach();
        w.focus(&field.focus_handle(cx), cx);
        state.find = Some(Find {
            input: field,
            hits: Hits::default(),
        });
        cx.notify();
    }

    fn close_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = &mut self.preview {
            state.find = None;
        }
        w.focus(&self.input.focus_handle(cx), cx);
        cx.notify();
    }

    fn advance_find(&mut self, backwards: bool, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(find) = self.preview.as_mut().and_then(|s| s.find.as_mut()) {
            find.hits.advance(backwards);
            w.focus(&find.input.focus_handle(cx), cx);
            cx.notify();
        }
    }

    pub(in super::super) fn handle_find_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(state) = self.preview.as_ref().filter(|state| state.searchable()) else {
            return false;
        };
        let composing = state
            .find
            .as_ref()
            .is_some_and(|f| f.input.read(cx).composing());
        match key_action(
            state.find.is_some(),
            composing,
            e.keystroke.key.as_str(),
            e.keystroke.modifiers,
        ) {
            Action::Pass => return false,
            Action::Edit => return true, // Let Space, IME and editing commands reach TextInput.
            Action::Open => self.open_find(w, cx),
            Action::Close => self.close_find(w, cx),
            Action::Next(backwards) => self.advance_find(backwards, w, cx),
            Action::Refresh => {
                // The query discards the child editor. Return focus before
                // dropping it so the next keystroke still reaches the panel.
                self.close_find(w, cx);
                self.refresh_results(cx);
            }
        }
        w.prevent_default();
        cx.stop_propagation();
        true
    }
}

fn tool(id: &'static str, caption: &'static str, p: Palette) -> Stateful<Div> {
    div()
        .debug_selector(|| id.into())
        .id(id)
        .role(Role::Button)
        .aria_label(tr(caption))
        .tab_index(0)
        .rounded(p.radius.min(px(5.)))
        .px(px(7.))
        .py(px(4.))
        .cursor_pointer()
        .text_size(px(12.))
        .text_color(p.on_soft)
        .bg(p.soft)
        .border_1()
        .border_color(p.line)
        .focus_visible(move |v| v.border_color(p.accent))
        .on_mouse_down(gpui::MouseButton::Left, |_, w, _| w.prevent_default())
        .hover(|d| d.bg(p.hover).text_color(p.text))
        .child(tr(caption))
}

impl Search {
    pub(super) fn find_bar(&self, state: &PreviewState, cx: &mut Context<Self>) -> Option<Div> {
        if !state.searchable() {
            return None;
        }
        let p = self.palette;
        let mut bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .px(px(12.))
            .pb(px(6.))
            .text_size(px(11.))
            .text_color(p.muted);
        if let Some(find) = &state.find {
            let h = &find.hits;
            let partial = state.payload.as_ref().is_some_and(|p| {
                p.truncated || (p.kind == "code" && p.text.lines().nth(CODE_LINES).is_some())
            });
            let label = if h.query.is_empty() {
                String::new()
            } else if h.offsets.is_empty() {
                tr("当前预览内未找到").to_owned()
            } else {
                format!("{} / {}", h.current + 1, h.offsets.len())
            };
            return Some(
                bar.child(div().flex_1().min_w_0().child(find.input.clone()))
                    .when(partial, |d| {
                        d.child(platform_win::locale::pick(
                            "仅查已显示部分",
                            "Shown text only",
                            "僅搜尋已顯示部分",
                        ))
                    })
                    .child(
                        div()
                            .id("preview-hit-count")
                            .debug_selector(|| format!("find-{}-of-{}", h.current, h.offsets.len()))
                            .flex_none()
                            .role(Role::Status)
                            .child(label),
                    )
                    .child(
                        tool("preview-prev", "上一处", p)
                            .on_click(cx.listener(|s, _, w, cx| s.advance_find(true, w, cx))),
                    )
                    .child(
                        tool("preview-next", "下一处", p)
                            .on_click(cx.listener(|s, _, w, cx| s.advance_find(false, w, cx))),
                    )
                    .child(
                        tool("preview-end-find", "关闭查找", p)
                            .on_click(cx.listener(|s, _, w, cx| s.close_find(w, cx))),
                    ),
            );
        }
        if let Some(payload) = &state.payload
            && payload.kind == "json"
        {
            bar = bar.child(tr(if state.pretty {
                "JSON · 排版"
            } else {
                "JSON · 原文"
            }));
            if matches!(payload.json, JsonLayout::Ready(_)) {
                bar = bar.child(
                    tool(
                        "preview-layout",
                        if state.pretty {
                            "显示原文"
                        } else {
                            "排版"
                        },
                        p,
                    )
                    .on_click(cx.listener(|s, _, _, cx| {
                        if let Some(state) = &mut s.preview {
                            state.pretty = !state.pretty;
                            state.scroll = Default::default();
                            cx.notify();
                        }
                    })),
                );
            }
        }
        Some(
            bar.child(
                tool("preview-find", "查找 Ctrl+F", p)
                    .on_click(cx.listener(|s, _, w, cx| s.open_find(w, cx))),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composition_and_spaces_cannot_escape_to_the_file_open_shortcuts() {
        let plain = gpui::Modifiers::default();
        let control = gpui::Modifiers {
            control: true,
            ..plain
        };
        assert_eq!(key_action(false, false, "f", control), Action::Open);
        assert_eq!(key_action(false, false, "space", plain), Action::Pass);
        assert_eq!(key_action(true, false, "space", plain), Action::Edit);
        assert_eq!(key_action(true, false, "escape", plain), Action::Close);
        assert_eq!(key_action(true, false, "f5", plain), Action::Refresh);
        assert_eq!(key_action(true, false, "f5", control), Action::Edit);
        assert_eq!(key_action(false, false, "f5", plain), Action::Pass);
        assert_eq!(key_action(true, false, "enter", plain), Action::Next(false));
        assert_eq!(
            key_action(
                true,
                false,
                "enter",
                gpui::Modifiers {
                    shift: true,
                    ..plain
                }
            ),
            Action::Next(true)
        );
        for key in ["enter", "escape", "space", "f5", "down"] {
            assert_eq!(key_action(true, true, key, plain), Action::Edit);
        }
    }

    #[test]
    fn find_only_visible_code_and_cycle_with_utf8_offsets() {
        let mut p = Preview {
            kind: "code",
            text: format!("{}命中 📎 命中\n命中\n", "x\n".repeat(CODE_LINES - 1)),
            ..Default::default()
        };
        let mut hits = Hits::default();
        let code = visible_text(&p, false);
        hits.reset(code, "命中");
        assert_eq!(hits.offsets.len(), 2);
        assert_eq!(&code[hits.selected().unwrap()], "命中");
        hits.advance(true);
        assert_eq!(hits.current, 1);
        hits.advance(false);
        assert_eq!(hits.current, 0);
        hits.reset(code, "");
        hits.advance(true);
        assert!(hits.selected().is_none());
        p.kind = "text";
        hits.reset(visible_text(&p, false), "命中");
        assert_eq!(hits.offsets.len(), 3);
    }

    #[test]
    fn raw_and_formatted_views_cannot_reuse_stale_offsets() {
        let p = Preview {
            kind: "json",
            text: r#"{"n":1}"#.into(),
            json: JsonLayout::Ready("{\n  \"n\": 1\n}".into()),
            ..Default::default()
        };
        let mut hits = Hits::default();
        hits.reset(visible_text(&p, false), "1");
        assert_eq!(hits.selected(), Some(5..6));
        let old = Rc::downgrade(&hits.reveal);
        hits.reset(visible_text(&p, true), "1");
        assert_eq!(hits.selected(), Some(9..10));
        assert!(old.upgrade().is_none());
    }
}
