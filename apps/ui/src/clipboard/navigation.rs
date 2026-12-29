//! One tab stop for the category strip and one for the virtualized history.
//! GPUI owns Enter/Space on regular buttons. Clipboard operations start on
//! the first key-down so they use the original content, owner and focus.
use super::*;
use gpui::{Pixels, ScrollHandle};

// The ordinal used for handle lookup must always match the tab order.
macro_rules! focus_stops {
    ($($stop:ident),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(super) enum Stop { $($stop),+ }

        impl Stop {
            const ALL: &'static [Self] = &[$(Self::$stop),+];
        }
    };
}

focus_stops! {
    Listen,
    Close,
    Recent,
    PinnedJump,
    Repair,
    Merge,
    Refresh,
    Search,
    Category,
    Pinned,
    History,
    Recognize,
    Table,
    DesktopPin,
    KeepText,
    CopyText,
    Moment,
    UnixSeconds,
    UnixMillis,
    MomentCopy,
    MomentClose,
    More,
    Copy,
    Paste,
    Preview,
    Todo,
    Pin,
    Remove,
    Clear,
    MergeLine,
    MergeBlank,
    MergeSpace,
    MergeComma,
    MergeBack,
    MergeReset,
    MergeStart,
    ClearBack,
}

pub(super) struct Navigation {
    handles: Vec<FocusHandle>,
    pub(super) scroll: ScrollHandle,
    pub(super) palette: Palette,
}

impl Navigation {
    pub(super) fn new(search: FocusHandle, palette: Palette, cx: &mut Context<Panel>) -> Self {
        let handles = Stop::ALL.iter().enumerate().map(|(index, &stop)| {
            let handle = if stop == Stop::Search {
                search.clone()
            } else {
                cx.focus_handle()
            };
            handle.tab_index(index as isize + 1).tab_stop(true)
        }).collect();
        Self {
            handles,
            scroll: ScrollHandle::new(),
            palette,
        }
    }

    pub(super) fn handle(&self, stop: Stop) -> &FocusHandle {
        &self.handles[stop as usize]
    }

    pub(super) fn focused(&self, w: &Window) -> Option<Stop> {
        self.handles
            .iter()
            .position(|handle| handle.is_focused(w))
            .map(|index| Stop::ALL[index])
    }

    pub(super) fn track(&self, stop: Stop, element: Stateful<Div>) -> Stateful<Div> {
        let ring = self.palette.accent;
        #[cfg(all(test, todo_view_tests))]
        let element = element.debug_selector(move || format!("clip-{stop:?}"));
        element
            .track_focus(self.handle(stop))
            // Mouse presses must not change the focus snapshot taken for a
            // copy, or cancel the user's active query/selection.
            .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
            .border_1()
            .focus_visible(move |style| style.border_color(ring))
    }
    pub(super) fn button(
        &self,
        stop: Stop,
        id: impl Into<gpui::ElementId>,
        label: &'static str,
        active: bool,
    ) -> Stateful<Div> {
        self.track(stop, super::button(self.palette, id, label, active))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Destination {
    Original,
    Recognition,
    Native,
}

fn activation(stop: Stop, key: &str) -> Destination {
    match (stop, key) {
        (Stop::CopyText, "enter" | "space") => Destination::Recognition,
        (Stop::Copy, "enter" | "space") | (Stop::Search | Stop::History, "enter") => {
            Destination::Original
        }
        _ => Destination::Native,
    }
}

fn category_at(category: Category, key: &str) -> Option<Category> {
    let n = Category::TABS.len();
    let index = match key {
        "left" => (category as usize + n - 1) % n,
        "right" => (category as usize + 1) % n,
        "home" => 0,
        "end" => n - 1,
        _ => return None,
    };
    Some(Category::TABS[index])
}

fn preview_offset(key: &str, current: Pixels, viewport: Pixels, maximum: Pixels) -> Pixels {
    // Retain a line of context when moving through a long OCR result.
    let page = (viewport - px(24.)).max(px(1.));
    match key {
        "home" => px(0.),
        "end" => -maximum,
        "pageup" => current + page,
        "pagedown" => current - page,
        _ => current,
    }
    .clamp(-maximum.max(px(0.)), px(0.))
}

impl Panel {
    pub(super) fn scroll_sheet(&self, key: &str, cx: &mut Context<Self>) {
        let scroll = &self.nav.scroll;
        let mut position = scroll.offset();
        position.y = preview_offset(
            key,
            position.y,
            scroll.bounds().size.height,
            scroll.max_offset().y,
        );
        scroll.set_offset(position);
        cx.notify();
    }

    pub(super) fn move_from_key(&mut self, step: isize, w: &mut Window, cx: &mut Context<Self>) {
        // GPUI resolves Up/Down bindings before capture_key_down. A menu
        // owns those keys until dismissed, even when the grid can scroll.
        if let Some(menu) = &mut self.menu {
            menu.step(step < 0);
            cx.notify();
            return;
        }
        if self.merge.as_ref().is_some_and(merge::Mode::reviewing) {
            self.scroll_sheet(if step > 0 { "pagedown" } else { "pageup" }, cx);
            return;
        }
        if !self.search_ready(cx) {
            return;
        }
        if self.nav.focused(w) == Some(Stop::Search) {
            if step > 0 {
                w.focus(self.nav.handle(Stop::History), cx);
                if self.scan.busy() && self.rows.is_empty() {
                    // Down can beat the debounced archive search. Keep the
                    // navigation with that scan, never a copy/paste request.
                    self.scan.move_after = Some(step);
                } else {
                    self.move_in_grid(step, false, cx);
                }
            }
            return;
        }
        if self.rows.is_empty() && !self.scan.busy() {
            return;
        }
        if !matches!(self.nav.focused(w), Some(Stop::Search | Stop::History)) {
            self.invalidate_intent();
            self.confirming = false;
            w.focus(self.nav.handle(Stop::History), cx);
            // Bring the existing selection into view first, without skipping
            // the first result after changing a category.
            if self.scan.busy() && self.rows.is_empty() {
                self.scan.move_after = Some(0);
            } else {
                self.move_by(0, cx);
            }
            return;
        }
        self.move_in_grid(step, true, cx);
    }

    // Returning true bypasses the panel's global accelerators. A native
    // button must still receive the bubbling event for its keyboard click.
    pub(super) fn navigate(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        if key == "tab" && (!modifiers.modified() || modifiers == Modifiers::shift()) {
            cx.stop_propagation();
            if !event.is_held && self.search_ready(cx) {
                self.invalidate_intent();
                self.confirming = false;
                if modifiers.shift {
                    w.focus_prev(cx)
                } else {
                    w.focus_next(cx)
                }
                if matches!(
                    self.nav.focused(w),
                    Some(
                        Stop::Recognize
                            | Stop::Table
                            | Stop::DesktopPin
                            | Stop::KeepText
                            | Stop::CopyText
                    )
                ) {
                    // The OCR buttons are inside the scrollable image preview.
                    self.nav.scroll.set_offset(Default::default());
                }
                cx.notify();
            }
            return true;
        }
        if modifiers.modified() {
            return false;
        }
        let Some(stop) = self.nav.focused(w) else {
            return !(key == "escape" && self.scope_picker.trigger_focused(w));
        };
        if stop == Stop::History && matches!(key, "delete" | "space" | "left" | "right") {
            cx.stop_propagation();
            match key {
                "delete" if !event.is_held => self.remove(cx),
                "space" if !event.is_held => self.toggle_preview(cx),
                "left" => self.move_in_grid(-1, false, cx),
                "right" => self.move_in_grid(1, false, cx),
                _ => {}
            }
            return true;
        }
        if matches!(key, "enter" | "space") {
            if stop == Stop::Paste {
                cx.stop_propagation();
                if !event.is_held
                    && let Some(action) = self.copy_action(false)
                {
                    self.copy_now(action, CopyMode::Minimize, w, cx);
                }
                return true;
            }
            let target = activation(stop, key);
            if target != Destination::Native {
                cx.stop_propagation();
                if !event.is_held
                    && let Some(action) = self.copy_action(target == Destination::Recognition)
                {
                    self.copy_now(action, CopyMode::Standard, w, cx);
                }
            } else if event.is_held && stop != Stop::Search {
                cx.stop_propagation();
            }
            return true;
        }
        if stop == Stop::Category
            && let Some(category) = category_at(self.category, key)
        {
            cx.stop_propagation();
            if !event.is_held {
                self.select_category(category, cx);
            }
            return true;
        }
        if !matches!(key, "pageup" | "pagedown")
            && !(stop == Stop::History && matches!(key, "home" | "end"))
        {
            return false;
        }
        cx.stop_propagation();
        if !self.search_ready(cx) || self.rows.is_empty() {
            return true;
        }
        if self.preview && !matches!(key, "home" | "end") {
            self.scroll_sheet(key, cx);
        } else {
            let bounds = self.list.viewport_bounds();
            let visible = (self.list.logical_scroll_top().item_ix..self.grid.len())
                .map_while(|i| self.list.bounds_for_item(i))
                .take_while(|r| r.top() < bounds.bottom())
                .filter(|r| r.bottom() > bounds.top())
                .count();
            let page = visible.saturating_sub(1).max(1) as isize;
            let delta = match key {
                "home" => -(self.rows.len() as isize),
                "end" => self.rows.len() as isize,
                "pageup" => -page,
                _ => page,
            };
            if matches!(key, "home" | "end") {
                self.move_by(delta, cx);
            } else {
                self.move_from_key(delta, w, cx);
            }
        }
        true
    }
}

#[test]
fn tab_order_matches_handle_indices_and_search_position() {
    assert_eq!(Stop::ALL.len(), 37);
    // PinnedJump and Repair are mutually exclusive. The visible actions on
    // the status rail precede the search field and category strip.
    assert_eq!(&Stop::ALL[..11], &[
        Stop::Listen, Stop::Close, Stop::Recent, Stop::PinnedJump, Stop::Repair,
        Stop::Merge, Stop::Refresh, Stop::Search, Stop::Category, Stop::Pinned, Stop::History,
    ]);
    assert_eq!(Stop::ALL.last(), Some(&Stop::ClearBack));
    for (index, &stop) in Stop::ALL.iter().enumerate() {
        assert_eq!(stop as usize, index);
    }
}

#[test]
fn keyboard_a_clipboard_actions_categories_and_preview_pages() {
    use Destination::*;
    for button in [
        Stop::Listen,
        Stop::Close,
        Stop::PinnedJump,
        Stop::Repair,
        Stop::Refresh,
        Stop::Category,
        Stop::Pinned,
        Stop::Recent,
        Stop::Clear,
        Stop::Recognize,
        Stop::Table,
        Stop::DesktopPin,
        Stop::KeepText,
        Stop::Moment,
        Stop::UnixSeconds,
        Stop::UnixMillis,
        Stop::MomentCopy,
        Stop::MomentClose,
        Stop::More,
        Stop::Preview,
        Stop::Todo,
        Stop::Pin,
        Stop::Remove,
    ] {
        for key in ["enter", "space"] {
            assert_eq!(activation(button, key), Native);
        }
    }
    assert_eq!(activation(Stop::Search, "space"), Native);
    assert_eq!(activation(Stop::Search, "enter"), Original);
    assert_eq!(activation(Stop::History, "enter"), Original);
    assert_eq!(activation(Stop::CopyText, "space"), Recognition);
    assert_eq!(activation(Stop::Copy, "enter"), Original);
    // Pinned is a separate focus stop, outside the category tab strip.
    assert!(category_at(Category::All, "left") == Some(Category::Files));
    assert!(category_at(Category::Files, "right") == Some(Category::All));
    assert!(category_at(Category::Files, "home") == Some(Category::All));
    let scroll = |key, y| preview_offset(key, px(y), px(200.), px(230.));
    assert_eq!(scroll("pagedown", 0.), px(-176.));
    assert_eq!(scroll("pagedown", -176.), px(-230.));
    assert_eq!(scroll("pageup", -16.), px(0.));
    assert_eq!(scroll("home", -230.), px(0.));
    assert_eq!(scroll("end", 0.), px(-230.));
}
