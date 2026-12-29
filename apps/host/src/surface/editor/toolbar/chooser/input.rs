//! Keep navigation and search separate from activation. Only a matching
//! press/release or a fresh Enter on a focused command can run an action.
use super::*;
#[cfg(test)]
#[path = "tests.rs"]
mod tests;

enum Effect {
    Stay,
    Close(bool),
    Execute(Action),
    Save(Slots, Slots),
}

fn next<T: Copy + PartialEq>(
    entries: &[(T, Area)],
    current: Option<T>,
    key: u16,
    shift: bool,
) -> Option<T> {
    let count = entries.len();
    if count == 0 {
        return None;
    }
    let index = current.and_then(|v| entries.iter().position(|e| e.0 == v));
    let cycle = |back| {
        let step = if back { count - 1 } else { 1 };
        let initial = if back { count - 1 } else { 0 };
        entries[index.map_or(initial, |i| (i + step) % count)].0
    };
    let Some(index) = index else {
        return Some(cycle(shift));
    };
    let (dx, dy) = match key {
        VK_HOME => return Some(entries[0].0),
        VK_END => return Some(entries[count - 1].0),
        VK_TAB => return Some(cycle(shift)),
        VK_LEFT => (-1, 0),
        VK_RIGHT => (1, 0),
        VK_UP => (0, -1),
        VK_DOWN => (0, 1),
        _ => return current,
    };
    let from = entries[index].1;
    let neighbor = entries
        .iter()
        .filter_map(|(id, r)| {
            let x = (r.x - from.x) * 2 + r.w - from.w;
            let y = (r.y - from.y) * 2 + r.h - from.h;
            let along = x * dx + y * dy;
            let cross = (x * dy - y * dx).abs();
            (along > 0
                && (if dx == 0 {
                    from.y != r.y
                } else {
                    from.x != r.x
                }))
            .then_some((along + cross * 2, *id))
        })
        .min_by_key(|v| v.0);
    Some(neighbor.map_or_else(|| cycle(dx + dy < 0), |v| v.1))
}

impl Panel {
    fn enter_page(&mut self, page: Page, from: Key) {
        self.parent = Some((from, self.offset));
        self.page = page;
        self.offset = 0;
        self.focus = None;
        self.reflow();
        self.focus = self.first();
    }

    fn first(&self) -> Option<Key> {
        self.cells
            .iter()
            .find(|v| matches!(v.key, Key::Run(_) | Key::Assign(_)))
            .map(|v| v.key)
    }

    fn scroll(&mut self, lines: isize) {
        self.offset = self.offset.saturating_add_signed(lines).min(self.limit);
        self.reflow();
    }

    fn choose(&mut self, key: Key) -> Effect {
        match key {
            Key::Close => return Effect::Close(false),
            Key::Back => {
                if let Some((from, offset)) = self.parent.take() {
                    self.page = Page::More;
                    self.focus = Some(from);
                    self.offset = offset;
                    self.reflow();
                } else if self.page == Page::More && !self.query.is_empty() {
                    self.query.clear();
                    self.filter();
                } else {
                    return Effect::Close(true);
                }
            }
            Key::Tab(tab) => {
                self.tab = tab;
                self.offset = 0;
                self.focus = Some(key);
                self.reflow();
            }
            Key::Search => {
                self.focus = Some(key);
                self.select_all = !self.query.is_empty();
            }
            Key::Help => self.enter_page(Page::Help, key),
            Key::Slot(slot) => self.enter_page(Page::Pins(slot), key),
            Key::Assign(tool) => {
                if let Page::Pins(slot) = self.page
                    && let Some(next) = self.source.slots.replace(slot, tool)
                {
                    return Effect::Save(self.source.slots, next);
                }
            }
            Key::Reset => return Effect::Save(self.source.slots, Slots::default()),
            Key::Previous => self.scroll(-(self.rows as isize)),
            Key::Next => self.scroll(self.rows as isize),
            Key::Run(Action::ConvertMenu) => self.enter_page(Page::Document, key),
            Key::Run(Action::Arrange) => self.enter_page(Page::Layers, key),
            Key::Run(a) => return Effect::Execute(a),
            Key::Label => {}
        }
        Effect::Stay
    }

    fn filter(&mut self) {
        self.offset = 0;
        self.focus = Some(Key::Search);
        self.select_all = false;
        self.high = None;
        self.reflow();
    }

    fn character(&mut self, unit: u16) {
        if self.page != Page::More || self.pressed.is_some() {
            return;
        }
        match unit {
            1 => {
                self.focus = Some(Key::Search);
                self.select_all = true;
                return;
            }
            8 => {
                if self.select_all {
                    self.query.clear();
                } else {
                    self.query.pop();
                }
            }
            0..=31 | 127 => return,
            0xd800..=0xdbff => {
                self.high = Some(unit);
                return;
            }
            _ => {
                let mut units = self
                    .high
                    .take()
                    .into_iter()
                    .filter(|_| (0xdc00..=0xdfff).contains(&unit))
                    .chain([unit]);
                let Some(Ok(ch)) = char::decode_utf16(&mut units).next() else {
                    return;
                };
                if ch.is_control() {
                    return;
                }
                if self.select_all {
                    self.query.clear();
                }
                if self.query.chars().count() < 48 {
                    self.query.push(ch);
                }
            }
        }
        self.filter();
    }

    fn key(&mut self, key: u16, shift: bool, first: bool) -> Effect {
        if key == VK_ESCAPE && first {
            self.pressed = None;
            return self.choose(Key::Back);
        }
        if self.pressed.is_some() {
            return Effect::Stay;
        }
        self.hover = None;
        match key {
            VK_RETURN if first => {
                if let Some(id) = self.focus
                    && id != Key::Search
                    && self.cell(id).is_some()
                {
                    return self.choose(id);
                }
            }
            VK_F1 if first && self.page == Page::More && self.source.simple => {
                return self.choose(Key::Help);
            }
            VK_PRIOR => return self.choose(Key::Previous),
            VK_NEXT => return self.choose(Key::Next),
            VK_DELETE if self.page == Page::More && self.focus == Some(Key::Search) => {
                self.query.clear();
                self.filter();
            }
            VK_DOWN | VK_TAB if self.focus == Some(Key::Search) && !shift => {
                self.focus = self.first().or(Some(Key::Search));
            }
            VK_DOWN | VK_UP if self.page == Page::Help => {
                self.scroll(if key == VK_DOWN { 1 } else { -1 })
            }
            VK_LEFT | VK_RIGHT | VK_DOWN | VK_UP | VK_TAB | VK_HOME | VK_END => {
                let entries = self
                    .cells
                    .iter()
                    .filter(|v| v.key != Key::Label)
                    .map(|v| (v.key, v.rect))
                    .collect::<Vec<_>>();
                let focused = self.focus.and_then(|f| self.cell(f));
                if matches!(self.focus, Some(Key::Run(_) | Key::Assign(_)))
                    && let Some(r) = focused
                {
                    let more = key == VK_DOWN && self.offset < self.limit;
                    let less = key == VK_UP && self.offset > 0;
                    if (more || less)
                        && !self.cells.iter().any(|v| {
                            matches!(v.key, Key::Run(_) | Key::Assign(_))
                                && v.rect.x == r.x
                                && ((more && v.rect.y > r.y) || (less && v.rect.y < r.y))
                        })
                    {
                        self.scroll(if more { 1 } else { -1 });
                        self.focus = self.hit((r.x + 1, r.y + 1)).or_else(|| self.first());
                        return Effect::Stay;
                    }
                }
                self.focus = next(&entries, self.focus, key, shift);
            }
            _ => {}
        }
        Effect::Stay
    }

    fn pointer(&mut self, msg: u32, wp: usize, at: Pt, captured: bool) -> Effect {
        match msg {
            WM_MOUSEMOVE => self.hover = self.hit(at),
            0x02a3 => self.hover = None,
            WM_MOUSEWHEEL if self.pressed.is_none() => {
                let delta = (wp >> 16) as i16;
                self.scroll(-isize::from(delta.signum()) * 3);
            }
            WM_LBUTTONDOWN => {
                if !inside(self.area, at) {
                    return Effect::Close(false);
                }
                self.pressed = self.hit(at);
                self.hover = self.pressed;
            }
            WM_LBUTTONUP => {
                if let Some(k) = self.pressed.take()
                    && captured
                    && self.hit(at) == Some(k)
                {
                    return self.choose(k);
                }
            }
            // A rapid second click must never activate a newly exposed command.
            WM_LBUTTONDBLCLK => self.pressed = None,
            WM_RBUTTONDOWN => return self.choose(Key::Back),
            _ => {}
        }
        Effect::Stay
    }
}

impl Canvas {
    fn focus_tool(&mut self, hwnd: HWND, next: Option<Action>) {
        let old = self.editor.keyboard_tool;
        self.invalidate_hover(hwnd, old);
        if next.is_some() {
            let hover = self.editor.hover_tool.take();
            self.invalidate_hover(hwnd, hover);
        }
        self.editor.keyboard_tool = next;
        self.invalidate_hover(hwnd, next);
    }

    fn can_focus_toolbar(&self) -> bool {
        let e = &self.editor;
        let typing = e.tool == Tool::Watermark
            || e.tool == Tool::Text && (e.text_origin.is_some() || e.selected.is_some());
        e.direct_toolbar()
            && self.editing
            && !self.pinned
            && self.pass.interactive()
            && self.anchor.is_none()
            && !e.composing
            && e.sampling.is_none()
            && !e.hide_tools
            && !e.busy()
            && e.palette.is_none()
            && e.chooser.is_none()
            && self.output_panel.is_none()
            && (e.keyboard_tool.is_some() || !typing)
    }

    fn toolbar_key(&mut self, hwnd: HWND, key: u16, shift: bool, first: bool) -> Option<Effect> {
        if !self.can_focus_toolbar() {
            return None;
        }
        let current = self.editor.keyboard_tool;
        match key {
            VK_RETURN if current.is_some() => {
                let action = current?;
                let still_visible = self.strip().items.iter().any(|v| v.0 == action)
                    || (action == Action::SkipHistory && self.history_bounds()[0].is_some());
                if first && still_visible && !self.editor.disabled(action) {
                    self.focus_tool(hwnd, None);
                    return Some(Effect::Execute(action));
                }
            }
            VK_ESCAPE if current.is_some() => self.focus_tool(hwnd, None),
            VK_F1 if first => {
                if let Some(panel) = Panel::new(self, Action::More, true) {
                    self.focus_tool(hwnd, None);
                    let hover = self.editor.hover_tool.take();
                    self.invalidate_hover(hwnd, hover);
                    panel.invalidate(hwnd);
                    self.editor.chooser = Some(Box::new(panel));
                }
            }
            VK_TAB | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END
                if key == VK_TAB || current.is_some() =>
            {
                let strip = self.strip();
                let mut keys = strip
                    .items
                    .iter()
                    .map(|&(a, _, r)| {
                        (
                            a,
                            Area {
                                x: r.left,
                                y: r.top,
                                w: r.right - r.left,
                                h: r.bottom - r.top,
                            },
                        )
                    })
                    .collect::<Vec<_>>();
                if let Some(r) = self.history_bounds()[0] {
                    keys.push((Action::SkipHistory, r));
                }
                self.focus_tool(hwnd, next(&keys, current, key, shift));
            }
            _ => {
                if current.is_some() && !matches!(key, VK_SHIFT | VK_CONTROL | VK_MENU) {
                    self.focus_tool(hwnd, None);
                }
                return None;
            }
        }
        Some(Effect::Stay)
    }
}

impl Editor {
    // CS_DBLCLKS can deliver the second down after the flyout is gone.
    fn swallow_menu_click(&mut self, msg: u32) -> bool {
        if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) {
            let last = std::mem::replace(&mut self.menu_click, self.chooser.is_some());
            self.swallow_up = last && msg == WM_LBUTTONDBLCLK && self.chooser.is_none();
            return self.swallow_up;
        }
        msg == WM_LBUTTONUP && std::mem::take(&mut self.swallow_up)
    }
}

// Let the surface handle IME composition messages normally. Committed
// WM_CHAR units go to search while the panel is up, never to a text mark.
pub(in crate::surface) fn event(hwnd: HWND, msg: u32, wp: usize, lp: isize, p: Pt) -> bool {
    if !matches!(
        msg,
        WM_LBUTTONDOWN
            | WM_LBUTTONDBLCLK
            | WM_LBUTTONUP
            | WM_RBUTTONDOWN
            | WM_RBUTTONUP
            | WM_MOUSEMOVE
            | WM_MOUSEWHEEL
            | WM_MOUSEHWHEEL
            | 0x02a3
            | WM_KEYDOWN
            | WM_CHAR
            | WM_KILLFOCUS
            | WM_CAPTURECHANGED
            | WM_CANCELMODE
            | WM_IME_STARTCOMPOSITION
            | WM_INPUTLANGCHANGE
            | WM_CLOSE
    ) {
        return false;
    }
    let mut consumed = false;
    let mut capture = false;
    let mut release = false;
    let mut effect = Effect::Stay;
    let mut copy = None;
    let mut original = None;
    let keyboard = msg == WM_KEYDOWN;
    let shift = if keyboard {
        unsafe { GetKeyState(VK_SHIFT.into()) < 0 }
    } else {
        wp & SHIFT_HELD != 0
    };
    let captured = matches!(msg, WM_LBUTTONUP | WM_LBUTTONDOWN) && unsafe { GetCapture() == hwnd };
    update(hwnd, |c| {
        let e = &mut c.editor;
        if e.swallow_menu_click(msg) {
            consumed = true;
            return;
        }
        let Some(mut panel) = e.chooser.take() else {
            if e.keyboard_tool.is_some()
                && matches!(
                    msg,
                    WM_LBUTTONDOWN
                        | WM_RBUTTONDOWN
                        | WM_MOUSEMOVE
                        | WM_KILLFOCUS
                        | WM_CANCELMODE
                        | WM_IME_STARTCOMPOSITION
                        | WM_INPUTLANGCHANGE
                )
            {
                c.focus_tool(hwnd, None);
            }
            if keyboard
                && (wp as u16 == VK_TAB || wp as u16 == VK_F1 || c.editor.keyboard_tool.is_some())
                && session::foreground(hwnd)
                && unsafe {
                    GetKeyState(VK_CONTROL.into()) >= 0
                        && GetKeyState(VK_MENU.into()) >= 0
                        && GetKeyState(VK_LWIN.into()) >= 0
                        && GetKeyState(VK_RWIN.into()) >= 0
                }
                && let Some(step) = c.toolbar_key(hwnd, wp as u16, shift, first_press(lp))
            {
                effect = step;
                consumed = true;
                original = Some(c.bmp);
            }
            return;
        };
        original = Some(c.bmp);
        let held = panel.pressed.is_some();
        let previous_hover = panel.hover;
        let previous_area = panel.area;
        let leave = matches!(msg, WM_KILLFOCUS | WM_CANCELMODE | WM_CLOSE)
            || (msg == WM_CAPTURECHANGED && held);
        let disabled = |id| match id {
            Some(Key::Run(a)) => e.disabled(a),
            Some(Key::Reset) => e.pinned_tools == Slots::default(),
            _ => false,
        };
        consumed = !leave;
        effect = if leave {
            Effect::Close(false)
        } else if matches!(msg, WM_IME_STARTCOMPOSITION | WM_INPUTLANGCHANGE)
            || (keyboard && e.composing)
        {
            consumed = false;
            Effect::Stay
        } else if keyboard && wp as u16 == VK_RETURN && disabled(panel.focus)
            || msg == WM_LBUTTONDOWN && disabled(panel.hit(p))
        {
            Effect::Stay
        } else if msg == WM_CHAR {
            panel.character(wp as u16);
            Effect::Stay
        } else if keyboard {
            panel.key(wp as u16, shift, first_press(lp))
        } else if e.composing {
            Effect::Stay
        } else if msg == WM_LBUTTONDOWN && !session::foreground(hwnd) {
            Effect::Close(false)
        } else {
            panel.pointer(msg, wp, p, captured)
        };
        if msg == WM_LBUTTONDOWN && panel.pressed == Some(Key::Run(Action::PinCopy)) {
            e.copy_start = Some(CopyPress {
                snapshot: unsafe { (GetClipboardSequenceNumber(), GetClipboardOwner()) },
                private: shift,
            });
        }
        if msg == WM_LBUTTONUP {
            copy = e.copy_start.take();
            if matches!(effect, Effect::Execute(Action::PinCopy))
                && copy.as_ref().is_none_or(|v| v.private != shift)
            {
                effect = Effect::Stay;
            }
        }
        if let Effect::Execute(a) = effect
            && e.disabled(a)
        {
            effect = Effect::Stay;
        }
        capture = !held && panel.pressed.is_some();
        release = held && (panel.pressed.is_none() || !matches!(effect, Effect::Stay));
        if !matches!(effect, Effect::Stay) {
            e.copy_start = None;
            e.swallow_up = msg == WM_LBUTTONDOWN;
            if matches!(effect, Effect::Close(true)) && keyboard && e.direct_toolbar() {
                e.keyboard_tool = Some(panel.trigger);
            }
            c.invalidate_hover(hwnd, Some(panel.trigger));
            Canvas::invalidate_bar_area(hwnd, previous_area);
        } else {
            if msg == WM_MOUSEMOVE && previous_hover != panel.hover {
                for key in [previous_hover, panel.hover].into_iter().flatten() {
                    if let Some(r) = panel.cell(key) {
                        Canvas::invalidate_bar_area(hwnd, r);
                    }
                }
            } else if msg != WM_MOUSEMOVE {
                if panel.area != previous_area {
                    Canvas::invalidate_bar_area(hwnd, previous_area);
                }
                panel.invalidate(hwnd);
            }
            e.chooser = Some(panel);
        }
    });
    // SetCapture / ReleaseCapture can synchronously re-enter the callback.
    unsafe {
        if capture {
            SetCapture(hwnd);
            if GetCapture() != hwnd {
                update(hwnd, |c| {
                    if let Some(panel) = &mut c.editor.chooser {
                        panel.pressed = None;
                    }
                    c.editor.copy_start = None;
                });
            }
        }
        if release && msg != WM_CAPTURECHANGED && GetCapture() == hwnd {
            ReleaseCapture();
        }
    }
    if matches!(effect, Effect::Execute(_) | Effect::Save(..)) && session::foreground(hwnd) {
        let action = CANVASES.with_borrow(|all| {
            let c = all.get(&hwnd)?;
            if original != Some(c.bmp)
                || c.pinned
                || !c.editing
                || c.editor.composing
                || c.editor.busy()
                || !c.editor.interactive_capture()
            {
                return None;
            }
            match effect {
                Effect::Execute(a) if !c.editor.disabled(a) => {
                    Some(Effect::Execute(c.editor.activate_button(a)))
                }
                Effect::Save(old, new)
                    if c.editor.simple_toolbar && old == c.editor.pinned_tools =>
                {
                    Some(Effect::Save(old, new))
                }
                _ => None,
            }
        });
        match action {
            Some(Effect::Execute(a)) => dispatch(
                hwnd,
                a,
                copy.map(|v| v.snapshot),
                shift && matches!(a, Action::Copy | Action::PinCopy),
            ),
            Some(Effect::Save(old, new)) => pins::save(hwnd, old, new),
            _ => {}
        }
    }
    consumed
}

impl Canvas {
    pub(in crate::surface) fn search_caret(&self) -> Option<RECT> {
        let panel = self.editor.chooser.as_ref()?;
        let r = panel.cell(Key::Search).unwrap_or(panel.area);
        Some(RECT {
            left: r.x + 8,
            top: r.y + 4,
            right: r.x + r.w - 8,
            bottom: r.y + r.h - 4,
        })
    }
}
