//! A single read-only Markdown document. Shares the selection assistant's
//! layout and scrollbars without creating a conversation or enabling links.
use super::*;
use gpui::{MouseMoveEvent, MouseUpEvent, ScrollEvent, point};

pub(crate) struct Reading {
    doc: Document,
    focus: FocusHandle,
    font: u8,
    scroll: ScrollHandle,
    drag: Option<scroll::Drag>,
    anchor: Option<(Unit, usize)>,
    selected: Option<Range<usize>>,
    follow: bool,
}

impl scroll::Owner for Reading {
    fn user_scroll(&mut self) {
        self.follow = false;
    }
    fn scroll_focus(&self) -> &FocusHandle {
        &self.focus
    }
    fn start_drag(&mut self, drag: scroll::Drag) {
        self.drag = Some(drag);
    }
}

impl Reading {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            doc: Document::default(),
            focus: cx.focus_handle(),
            font: 16,
            scroll: ScrollHandle::new(),
            drag: None,
            anchor: None,
            selected: None,
            follow: true,
        }
    }
    pub(crate) fn set(&mut self, raw: &str, streaming: bool, cx: &mut Context<Self>) {
        if !self.doc.streaming {
            self.selected = None;
            self.anchor = None;
            self.follow = true;
            self.scroll.set_offset(point(px(0.), px(0.)));
        }
        self.doc.update_markdown(raw, streaming);
        if self.follow && self.doc.streaming {
            self.scroll.scroll_to_bottom();
        }
        cx.notify();
    }
    pub(crate) fn resize_text(&mut self, delta: i8, cx: &mut Context<Self>) {
        self.font = self.font.saturating_add_signed(delta).clamp(12, 26);
        self.doc.frame.take();
        cx.notify();
    }
    pub(crate) fn key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let mods = e.keystroke.modifiers;
        let scroll = &self.scroll;
        let page = scroll.bounds().size.height.max(px(40.)) - px(24.);
        let y = scroll.offset().y;
        match e.keystroke.key.as_str() {
            "a" if mods.control => self.selected = Some(0..self.doc.text.len()),
            "c" | "insert" if mods.control => {
                let Some(text) = self
                    .selected
                    .clone()
                    .and_then(|range| self.doc.text.get(range))
                    .filter(|s| !s.is_empty())
                else {
                    return false;
                };
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_owned()));
            }
            key if !mods.control && !mods.alt => {
                let next = match key {
                    "up" => y + px(36.),
                    "down" => y - px(36.),
                    "pageup" => y + page,
                    "pagedown" => y - page,
                    "home" => px(0.),
                    "end" => -scroll.max_offset().y,
                    _ => return false,
                };
                scroll.set_offset(point(px(0.), next.clamp(-scroll.max_offset().y, px(0.))));
            }
            _ => return false,
        }
        self.follow = false;
        cx.notify();
        true
    }
    fn extend(&mut self, layout: &[Region], pos: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(drag) = self.drag.as_ref() {
            drag.move_to(pos);
            cx.notify();
            return;
        }
        let Some((unit, anchor)) = self.anchor else {
            return;
        };
        let text = &self.doc.text;
        if text.is_char_boundary(anchor)
            && let Some((end, _)) = render::hit(layout, text, pos)
            && text.is_char_boundary(end)
        {
            self.selected =
                Some(unit.span(text, anchor.min(end)).start..unit.span(text, anchor.max(end)).end);
            cx.notify();
        }
    }
    fn release(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.anchor = None;
        self.drag = None;
    }
}

impl Render for Reading {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::current(w);
        let viewport = Viewport {
            width: self.scroll.bounds().size.width,
            height: w.viewport_size().height,
            scale: w.scale_factor(),
            dragging: false,
        };
        let selected = self
            .selected
            .clone()
            .filter(|r| !r.is_empty() && self.doc.text.get(r.clone()).is_some());
        let (body, layout) = self.doc.render(selected, &viewport, palette, cx);
        let moving = layout.clone();
        div()
            .size_full()
            .relative()
            .track_focus(&self.focus)
            .text_size(px(self.font as f32))
            .line_height(px(self.font as f32 * 1.72))
            .text_color(palette.text)
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                if e.dragging() {
                    this.extend(&moving, e.position, cx);
                } else {
                    this.anchor = None;
                    this.drag = None;
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release))
            .child(
                div()
                    .id("translation-text")
                    .size_full()
                    .px(px(18.))
                    .py(px(10.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .on_scroll(cx.listener(|this, _: &ScrollEvent, _, _| this.follow = false))
                    .child(body.cursor_text().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                            let Some((hit, _)) = render::hit(&layout, &this.doc.text, e.position)
                            else {
                                return;
                            };
                            this.follow = false;
                            this.anchor = Some((Unit::from_click_count(e.click_count), hit));
                            w.focus(&this.focus, cx);
                            this.extend(&layout, e.position, cx);
                            cx.stop_propagation();
                        }),
                    )),
            )
            .child(scroll::bar(&self.scroll, palette.muted, cx))
    }
}
