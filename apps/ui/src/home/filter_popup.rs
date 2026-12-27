//! Anchored, single-choice menus shared by settings, filter bars and forms.
//! Only the trigger takes part in layout. Its first child's prepainted bounds
//! include the page's scroll offset and are already in logical window pixels.
use super::{general::rgb, input};
use gpui::{
    App, Bounds, ClickEvent, Context, Div, Entity, FocusHandle, Focusable,
    MouseButton, Pixels, Role, ScrollStrategy, SharedString, Stateful, Subscription, UniformListScrollHandle,
    Window, anchored, deferred, div, point, prelude::*, px, uniform_list,
};
use platform_win::locale::pick;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
};

pub(crate) type Key = Option<String>;
pub(crate) type Choice = (Key, String);
type Session = Rc<RefCell<Option<Menu>>>;
type Choose = Rc<dyn Fn(&Key, &mut Window, &mut App)>;

const ROW: f32 = 30.;
const SEARCH_AT: usize = 10;
const MIN_WIDTH: f32 = 150.;

#[derive(Clone, Copy, PartialEq)]
struct Placement {
    entry_y: f32,
    trigger: Bounds<Pixels>,
    page: Bounds<Pixels>,
}

struct Menu {
    id: SharedString,
    placement: Placement,
    query: String,
    cursor: Key,
    index: Option<usize>,
    keyboard: bool,
    scroll: UniformListScrollHandle,
}

pub(crate) struct Picker {
    menu: Session,
    trail: crate::motion::Trail,
    last: RefCell<Option<SharedString>>,
    focus: FocusHandle,
    triggers: RefCell<HashMap<SharedString, FocusHandle>>,
    search: Entity<input::TextInput>,
    _subscriptions: [Subscription; 3],
}

impl Picker {
    pub(crate) fn new<P: 'static>(w: &mut Window, cx: &mut Context<P>) -> Self {
        let menu: Session = Rc::default();
        let focus = cx.focus_handle();
        let search = input::field(cx, w, "搜索", "搜索", 0, String::new());
        search.update(cx, |f, _| {
            f.compact = true;
            f.embedded_right_padding = Some(px(4.));
        });
        let session = menu.clone();
        let changed = cx.observe(&search, move |_, field, cx| {
            let field = field.read(cx);
            if field.composing() {
                return;
            }
            if let Some(m) = session.borrow_mut().as_mut() {
                let query = field.query().trim().to_lowercase();
                if m.query != query {
                    m.query = query;
                    m.index = None;
                    m.keyboard = true;
                    cx.notify();
                }
            }
        });
        let session = menu.clone();
        let blur = cx.on_focus_out(&focus, w, move |_, _, _, cx| {
            if session.borrow_mut().take().is_some() {
                cx.notify();
            }
        });
        let session = menu.clone();
        let activation = cx.observe_window_activation(w, move |_, w, cx| {
            if !w.is_window_active() && session.borrow_mut().take().is_some() {
                cx.notify();
            }
        });
        Self {
            menu,
            trail: Default::default(),
            last: RefCell::new(None),
            focus,
            triggers: RefCell::default(),
            search,
            _subscriptions: [changed, blur, activation],
        }
    }

    pub(crate) fn close(&self) {
        self.menu.borrow_mut().take();
        self.trail.clear();
    }

    /// A parent dialog can restore focus to the visible trigger after a
    /// confirmation closes. The menu and its search field are gone by then.
    pub(crate) fn close_for_modal(&self) -> Option<FocusHandle> {
        let trigger = self.menu.borrow().as_ref()
            .and_then(|menu| self.triggers.borrow().get(&menu.id).cloned());
        self.close();
        trigger
    }

    pub(crate) fn trigger_focused(&self, w: &Window) -> bool {
        self.triggers.borrow().values().any(|h| h.is_focused(w))
    }

    pub(crate) fn is_open(&self) -> bool {
        self.menu.borrow().is_some()
    }

    /// Dynamic settings can drop the active trigger while other buttons
    /// remain. A trigger that reappears later must not reopen its old menu.
    pub(super) fn retain_trigger(&self, visible: impl FnOnce(&str) -> bool) {
        let stale = self.menu.borrow().as_ref().is_some_and(|m| !visible(&m.id));
        if stale {
            self.close();
        }
    }

    /// Fixed setting choices preserve the existing numeric preference values.
    pub(crate) fn setting<P: 'static>(
        &self,
        id: impl Into<SharedString>,
        label: &'static str,
        names: impl AsRef<[&'static str]>,
        current: usize,
        width: f32,
        enabled: bool,
        cx: &mut Context<P>,
        commit: impl Fn(&mut P, usize, &mut Window, &mut Context<P>) + 'static,
    ) -> Stateful<Div> {
        use platform_win::locale::tr;
        let names = names.as_ref();
        let len = names.len();
        self.button(
            id, tr(label).to_owned(), tr(names[current]).to_owned(), width, enabled,
            Some(current.to_string()),
            || names.iter().enumerate().map(|(i, &name)| {
                (Some(i.to_string()), tr(name).to_owned())
            }).collect(),
            move |owner, value, w, cx| {
                if let Some(index) = value.and_then(|key| key.parse::<usize>().ok()).filter(|&i| i < len) {
                    commit(owner, index, w, cx);
                }
            },
            cx,
        )
    }

    /// Build candidates only for the open menu. A refresh can reorder them,
    /// so both the keyboard cursor and the commit callback use stable keys.
    pub(crate) fn button<P: 'static>(
        &self,
        id: impl Into<SharedString>,
        label: String,
        caption: String,
        width: f32,
        enabled: bool,
        selected: Key,
        choices: impl FnOnce() -> Vec<Choice>,
        on_select: impl Fn(&mut P, Key, &mut Window, &mut Context<P>) + 'static,
        cx: &mut Context<P>,
    ) -> Stateful<Div> {
        self.button_with_indicator(
            id, label, caption, width, enabled, selected, choices, on_select,
            Indicator::Chevron, None, cx,
        )
    }

    /// Form fields fill their column. The measured trigger anchors the menu
    /// even when the column is resized or the form is scrolled.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn field<P: 'static>(
        &self,
        id: impl Into<SharedString>,
        label: &'static str,
        caption: String,
        leading: Option<Div>,
        selected: Key,
        choices: impl FnOnce() -> Vec<Choice>,
        on_select: impl Fn(&mut P, Key, &mut Window, &mut Context<P>) + 'static,
        cx: &Context<P>,
    ) -> Stateful<Div> {
        self.button_with_indicator(
            id, label.to_owned(), caption, MIN_WIDTH, true, selected, choices, on_select,
            Indicator::Chevron, leading, cx,
        ).w_full().min_w_0()
    }

    /// The search window's sort control uses the shared dropdown shell and
    /// floating menu, with a two-arrow direction icon instead of a chevron.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn sort_button<P: 'static>(
        &self,
        id: impl Into<SharedString>,
        label: String,
        caption: String,
        width: f32,
        ascending: bool,
        selected: Key,
        choices: impl FnOnce() -> Vec<Choice>,
        on_select: impl Fn(&mut P, Key, &mut Window, &mut Context<P>) + 'static,
        cx: &mut Context<P>,
    ) -> Stateful<Div> {
        self.button_with_indicator(
            id, label, caption, width, true, selected, choices, on_select,
            Indicator::Sort(ascending), None, cx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn button_with_indicator<P: 'static>(
        &self,
        id: impl Into<SharedString>,
        label: String,
        caption: String,
        width: f32,
        enabled: bool,
        selected: Key,
        choices: impl FnOnce() -> Vec<Choice>,
        on_select: impl Fn(&mut P, Key, &mut Window, &mut Context<P>) + 'static,
        indicator: Indicator,
        leading: Option<Div>,
        cx: &Context<P>,
    ) -> Stateful<Div> {
        let id: SharedString = id.into();
        let trigger = self.triggers.borrow_mut().entry(id.clone())
            .or_insert_with(|| cx.focus_handle().tab_index(0).tab_stop(true))
            .clone();
        let expanded = self.menu.borrow().as_ref().is_some_and(|m| m.id == id);
        if expanded && !enabled {
            self.close();
        }
        let owner = cx.entity_id();
        let geometry = Rc::new(Cell::new(None));
        let measured = geometry.clone();
        let session = self.menu.clone();
        let button_focus = trigger.clone();
        let panel_focus = self.focus.clone();
        let prepaint_id = id.clone();
        let base = div()
            .on_children_prepainted(move |children, w, cx| {
                let Some(bounds) = children.first() else { return };
                let placement = Placement {
                    entry_y: crate::motion::entry_y(w),
                    trigger: bounds.inset(px(-1.)),
                    page: w.content_mask().bounds,
                };
                measured.set(Some(placement));
                if !expanded { return; }
                // Allow the anchor to finish entering. A real page scroll,
                // resize or toolbar reflow still invalidates the session.
                let mut session = session.borrow_mut();
                let Some(menu) = session.as_mut().filter(|m| m.id == prepaint_id) else { return };
                let old = menu.placement;
                menu.placement = placement;
                if old.trigger == placement.trigger && old.page == placement.page { return; }
                if old.follows_entry(placement) {
                    // The deferred panel was sized before prepaint. Include
                    // one final reposition on the settled frame.
                    w.defer(cx, move |_, cx| cx.notify(owner));
                } else {
                    session.take();
                    let focus = button_focus.clone();
                    let panel = panel_focus.clone();
                    w.defer(cx, move |w, cx| {
                        if panel.contains_focused(w, cx) {
                            w.focus(&focus, cx);
                        }
                        cx.notify(owner);
                    });
                }
            })
            .id(id.clone())
            .role(Role::Button)
            .aria_label(format!("{label}，{caption}"))
            .aria_expanded(enabled && expanded)
            .flex_none()
            .w(px(width))
            .max_w_full()
            .h(px(if super::general::compact() { 28. } else { 32. }))
            .border_1()
            .border_color(if expanded { super::field_focus_color() } else { rgb(0xe0e6ee) })
            .rounded(super::general::edge(7.))
            .bg(rgb(if enabled && expanded { 0xe2e9f2 } else { 0xfafcfe }))
            .text_color(rgb(if enabled { 0x152d47 } else { 0x7b8797 }))
            .text_size(px(13.))
            .child(
                div().size_full().px(px(9.)).flex().items_center().gap(px(7.))
                    .children(leading)
                    .child(div().flex_1().min_w_0().text_ellipsis().child(caption.clone()))
                    .child(match indicator {
                        Indicator::Chevron => crate::motion::chevron(expanded, rgb(0x637486)),
                        Indicator::Sort(ascending) => sort_indicator(ascending),
                    }),
            );
        if !enabled {
            return base.opacity(0.68);
        }
        let menu = self.menu.clone();
        let focus = self.focus.clone();
        let restore = trigger.clone();
        let search = self.search.clone();
        let current = selected.clone();
        let hit = geometry.clone();
        let toggle_id = id.clone();
        let toggle = Rc::new(move |keyboard: bool, w: &mut Window, cx: &mut App| {
            let Some(placement) = geometry.get() else { return };
            if menu.borrow_mut().take().is_some_and(|m| m.id == toggle_id) {
                w.focus(&restore, cx);
            } else {
                input::sync_text(&search, "", w, cx);
                menu.replace(Some(Menu {
                    id: toggle_id.clone(),
                    placement,
                    query: String::new(),
                    cursor: current.clone(),
                    index: None,
                    keyboard,
                    scroll: UniformListScrollHandle::new(),
                }));
                w.focus(&focus, cx);
            }
            cx.notify(owner);
        });
        let arrows = toggle.clone();
        let handle = trigger.clone();
        let mut button = base
            .track_focus(&trigger)
            .cursor_pointer()
            .hover(|d| d.bg(rgb(0xe2e9f2)))
            .active(|d| d.bg(gpui::rgb(super::general::colors().pressed)))
            .focus_visible(|d| d.border_color(rgb(0x20344a)))
            .on_click(move |e, w, cx| {
                // The deferred list is a child in the dispatch tree, but isn't
                // part of the button's pointer target.
                let keyboard = matches!(e, ClickEvent::Keyboard(_));
                if keyboard || hit.get().is_some_and(|p| p.trigger.contains(&e.position())) {
                    toggle(keyboard, w, cx);
                }
            })
            .on_key_down(move |e, w, cx| {
                if handle.is_focused(w) && matches!(e.keystroke.key.as_str(), "down" | "up") {
                    arrows(true, w, cx);
                    cx.stop_propagation();
                }
            });
        if !expanded {
            if estimate(&caption) > width - 38. {
                button = button.tooltip(move |_, cx| cx.new(|_| Hint(caption.clone())).into());
            }
            if self.last.borrow().as_ref() == Some(&id) && self.menu.borrow().is_none() {
                button = button.children(self.trail.exit(false, 70., rgb(0xffffff)));
            }
            return button;
        }
        self.last.replace(Some(id.clone()));
        let session = self.menu.clone();
        let restore = trigger.clone();
        let old = selected.clone();
        let choose_id = id.clone();
        let choose = cx.listener(move |parent, key: &Key, w, cx| {
            if !session.borrow().as_ref().is_some_and(|m| m.id == choose_id) {
                return;
            }
            session.borrow_mut().take();
            w.focus(&restore, cx);
            if *key != old {
                on_select(parent, key.clone(), w, cx);
            }
            cx.notify();
        });
        button.child(self.panel(label, trigger, selected, choices(), Rc::new(choose), cx))
    }

    fn panel<P: 'static>(
        &self,
        label: String,
        trigger: FocusHandle,
        selected: Key,
        mut items: Vec<Choice>,
        choose: Choose,
        cx: &Context<P>,
    ) -> gpui::Deferred {
        let mut session = self.menu.borrow_mut();
        let m = session.as_mut().expect("expanded filter");
        let searchable = items.len() >= SEARCH_AT || !m.query.is_empty();
        let focus_search = searchable && m.index.is_none() && m.query.is_empty();
        let width = items.iter().fold(MIN_WIDTH, |width, (_, text)| {
            width.max(estimate(text) + 54.)
        });
        // Size from the entire set so typing a search never moves the field.
        let (origin, width, body_h) = m.placement.fit(width, items.len(), searchable);
        if !m.query.is_empty() {
            items.retain(|(_, name)| name.to_lowercase().contains(&m.query));
        }
        let active = items.iter().position(|(key, _)| *key == m.cursor)
            .or_else(|| (!items.is_empty()).then_some(0));
        if active != m.index {
            if let Some(i) = active {
                m.cursor = items[i].0.clone();
                m.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
            }
            m.index = active;
        }
        let keyboard = m.keyboard;
        let rect = m.placement.trigger;
        let id = m.id.clone();
        let scroll = m.scroll.clone();
        drop(session);

        let owner = cx.entity_id();
        let items = Rc::new(items);
        let keys = items.clone();
        let dismiss = self.menu.clone();
        let session = self.menu.clone();
        let field = self.search.clone();
        let commit = choose.clone();
        let mut panel = div()
            .when(focus_search, |panel| {
                let menu_focus = self.focus.clone();
                let input_focus = self.search.focus_handle(cx);
                panel.on_children_prepainted(move |_, w, cx| {
                    let menu = menu_focus.clone();
                    let input = input_focus.clone();
                    w.defer(cx, move |w, cx| {
                        if menu.is_focused(w) {
                            w.focus(&input, cx);
                        }
                    });
                })
            })
            .id("filter-panel")
            .debug_selector(|| "filter-panel".into())
            .occlude()
            .track_focus(&self.focus)
            .role(Role::List)
            .aria_label(label)
            .cursor_default()
            .w(width)
            .h(body_h + px(if searchable { 48. } else { 12. }))
            .flex_none()
            .flex()
            .flex_col()
            .p(px(5.))
            .rounded(super::general::edge(8.))
            .border_1()
            .border_color(rgb(0xe0e6ee))
            .bg(rgb(0xffffff))
            .text_color(rgb(0x152d47))
            .text_size(px(13.))
            .shadow_md()
            .on_mouse_down_out(move |event, w, cx| {
                // A second press on the same trigger must reach its click handler
                // without focus-out dismissing and immediately reopening it.
                if event.button == MouseButton::Left && rect.contains(&event.position) {
                    w.prevent_default();
                } else if dismiss.borrow_mut().take().is_some() {
                    w.prevent_default();
                    cx.stop_propagation();
                    cx.notify(owner);
                }
            })
            .capture_key_down(move |event, w, cx| {
                let key = event.keystroke.key.as_str();
                let editing = searchable && field.focus_handle(cx).is_focused(w);
                if editing && field.read(cx).composing() {
                    return;
                }
                match key {
                    "escape" | "tab" => {
                        session.borrow_mut().take();
                        w.focus(&trigger, cx);
                        if key == "tab" {
                            // The previous frame still contains the search input
                            // of the closing popup. Never leave the focus there.
                            for _ in 0..2 {
                                if event.keystroke.modifiers.shift {
                                    w.focus_prev(cx);
                                } else {
                                    w.focus_next(cx);
                                }
                                if !field.focus_handle(cx).is_focused(w) { break; }
                            }
                        }
                    }
                    "f" if searchable && event.keystroke.modifiers.control => {
                        w.focus(&field.focus_handle(cx), cx);
                    }
                    "home" | "end" | "space" if editing => return,
                    "up" | "down" | "home" | "end" | "pageup" | "pagedown" => {
                        let mut open = session.borrow_mut();
                        if let Some(m) = open.as_mut().filter(|m| m.id == id)
                            && let Some(i) = m.index
                            && !keys.is_empty()
                        {
                            let last = keys.len() - 1;
                            let next = match key {
                                "home" => 0,
                                "end" => last,
                                "up" => i.saturating_sub(1),
                                "down" => i + 1,
                                "pageup" => i.saturating_sub(7),
                                _ => i + 7,
                            }.min(last);
                            m.cursor = keys[next].0.clone();
                            m.index = Some(next);
                            m.keyboard = true;
                            m.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
                        }
                    }
                    "enter" | "space" => {
                        let cursor = session.borrow().as_ref().and_then(|m| m.index);
                        if let Some((key, _)) = cursor.and_then(|i| keys.get(i)) {
                            commit(key, w, cx);
                        }
                    }
                    _ => return,
                }
                w.prevent_default();
                cx.stop_propagation();
                cx.notify(owner);
            });
        if searchable {
            panel = panel.child(
                div().flex_none().mb(px(4.)).px(px(4.)).h(px(32.)).rounded(px(7.))
                    .bg(rgb(0xf2f6fa)).child(self.search.clone()),
            );
        }
        let n = items.len();
        if n == 0 {
            panel = panel.child(
                div().h(body_h).p(px(7.)).text_color(rgb(0x637486))
                    .child(pick("没有匹配项", "No matches", "沒有符合的項目")),
            );
        } else {
            let list = uniform_list("filter-options", n, move |range, _, _| {
                range.map(|i| {
                    let (key, title) = &items[i];
                    let current = key == &selected;
                    let highlighted = active == Some(i);
                    let mut hash = DefaultHasher::new();
                    key.hash(&mut hash);
                    let value = key.clone();
                    let apply = choose.clone();
                    div().id(("filter-choice", hash.finish()))
                        .debug_selector(|| format!("filter-option-{i}"))
                        .role(Role::ListItem)
                        .aria_label(title.clone())
                        .aria_selected(current)
                        .aria_position_in_set(i + 1)
                        .aria_size_of_set(n)
                        .when(highlighted, |v| v.aria_active_descendant())
                        .w_full().h(px(ROW)).px(px(8.))
                        .flex().items_center().gap(px(7.)).rounded(px(7.))
                        .border_1().border_color(gpui::transparent_black())
                        .when(current, |d| d.bg(rgb(0xe0ecfa)).text_color(super::selected_text()))
                        .when(highlighted && keyboard, |v| v.border_color(if current {
                            super::selected_text()
                        } else { super::field_focus_color() }))
                        .cursor_pointer()
                        .when(!current, |d| d.hover(|v| v.bg(rgb(0xeff3f8))))
                        .when(estimate(title) > f32::from(width) - 54., |v| {
                            let hint = title.clone();
                            v.tooltip(move |_, cx| cx.new(|_| Hint(hint.clone())).into())
                        })
                        .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                        .on_click(move |_, w, cx| {
                            cx.stop_propagation();
                            apply(&value, w, cx);
                        })
                        .child(div().flex_1().min_w_0().text_ellipsis().child(title.clone()))
                        .child(div().flex_none().w(px(14.)).when(current, |v| {
                            v.child(icon("\u{e73e}", 12.).text_color(super::selected_text()))
                        }))
                }).collect()
            }).track_scroll(&scroll).w_full().h(body_h.min(px(ROW * n as f32)));
            panel = panel.child(list);
        }
        let panel = super::enter(self.trail.track(panel), "picker-in", super::Effect::Menu);
        // Above page overlays and dialogs (priority 2) because pickers can live inside them.
        deferred(anchored().position(origin).snap_to_window().child(panel)).with_priority(3)
    }
}

impl Placement {
    fn follows_entry(self, next: Self) -> bool {
        let shift = self.entry_y - next.entry_y;
        // The clipping rect can be intersected with a stationary parent.
        let follows = |a: Pixels, b: Pixels| {
            let distance = f32::from(a - b);
            distance >= 0. && distance <= shift + 1.
        };
        shift > 0.
            && self.trigger.size == next.trigger.size
            && self.trigger.left() == next.trigger.left()
            && self.page.left() == next.page.left()
            && self.page.right() == next.page.right()
            && follows(self.page.top(), next.page.top())
            && follows(self.page.bottom(), next.page.bottom())
            && (f32::from(self.trigger.top() - next.trigger.top()) - shift).abs() <= 1.
    }

    fn fit(self, width: f32, count: usize, searchable: bool) -> (gpui::Point<Pixels>, Pixels, Pixels) {
        let rect = self.trigger;
        let left = self.page.left() + px(8.);
        let right = self.page.right() - px(8.);
        let width = px(width.min(280.)).max(rect.size.width).min((right - left).max(px(1.)));
        let x = if rect.right() - width >= left { rect.right() - width } else { rect.left() };
        let x = x.min(right - width).max(left);
        // Keep the native title bar clear even when a parent does not clip.
        let top = self.page.top().max(px(48.)) + px(8.);
        let bottom = self.page.bottom() - px(8.);
        let above = rect.top() - top - px(5.);
        let below = bottom - rect.bottom() - px(5.);
        let chrome = px(if searchable { 48. } else { 12. });
        let natural = px(ROW * count.clamp(1, 8) as f32) + chrome;
        let height = natural.min(px(260.)).min(above.max(below)).max(chrome + px(ROW));
        let y = if below < height && above > below {
            rect.top() - px(5.) - height
        } else {
            rect.bottom() + px(5.)
        };
        (point(x, y.max(top)), width, height - chrome)
    }
}

fn icon(glyph: &'static str, size: f32) -> Div {
    div().flex_none().font_family("Segoe Fluent Icons").text_size(px(size)).child(glyph)
}

#[derive(Clone, Copy)]
enum Indicator {
    Chevron,
    Sort(bool),
}

fn sort_indicator(ascending: bool) -> Div {
    let tones = super::general::colors();
    let active = gpui::rgb(tones.link);
    let idle = gpui::rgb(tones.secondary).alpha(0.35);
    div()
        .flex_none()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .font_family("Segoe Fluent Icons")
        .text_size(px(7.))
        .line_height(px(6.))
        .child(
            div()
                .text_color(if ascending { active } else { idle })
                .child("\u{e70e}"),
        )
        .child(
            div()
                .text_color(if ascending { idle } else { active })
                .child("\u{e70d}"),
        )
}

fn estimate(label: &str) -> f32 {
    label.chars().take(48).map(|c| if c.is_ascii() { 8. } else { 13. }).sum()
}

struct Hint(String);

impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().max_w(px(360.)).px(px(10.)).py(px(6.)).rounded(px(7.)).shadow_md()
            .bg(rgb(0xffffff)).text_color(rgb(0x152d47)).text_size(px(12.))
            .child(self.0.clone())
    }
}
