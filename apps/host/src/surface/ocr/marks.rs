//! Annotation ranges belong to the OCR source. Selection and the quick bar
//! are transient and are deliberately excluded from image export and undo.
use super::*;
use std::{collections::VecDeque, ops::Range};
mod bar;
#[cfg(test)]
mod chrome_tests;
mod text;
use text::{Row, Scene};

const MAX_RUNS: usize = 2000;
const HISTORY: usize = 100;
const COLORS: [u32; 3] = [0xffd54f, 0x64b5f6, 0x81c784];
const RED: u32 = 0xe53935;

fn inside(a: Area, p: Pt) -> bool {
    (a.x..a.x + a.w).contains(&p.0) && (a.y..a.y + a.h).contains(&p.1)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Command {
    Color(u8),
    Underline,
    Strike,
    Width(u8),
    Clear,
    ClearAll,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Style {
    color: u8,
    line: u8,
    width: u8,
}
impl Style {
    fn matches(self, command: Command) -> bool {
        match command {
            Command::Color(n) => self.color == n,
            Command::Underline => self.line == 1,
            Command::Strike => self.line == 2,
            Command::Width(w) => self.line != 0 && self.width == w,
            _ => false,
        }
    }
    fn patch(&mut self, command: Command, remove: bool) {
        match command {
            Command::Color(n) => self.color = if remove { 0 } else { n },
            Command::Underline | Command::Strike => {
                self.line = if remove {
                    0
                } else if command == Command::Underline {
                    1
                } else {
                    2
                };
                if remove {
                    self.width = 0;
                } else if self.width == 0 {
                    self.width = 2;
                }
            }
            Command::Width(n) if self.line != 0 => self.width = n,
            Command::Width(_) => {}
            Command::Clear | Command::ClearAll => *self = Self::default(),
        }
    }
}

#[derive(PartialEq, Eq)]
struct Run {
    range: Range<usize>,
    style: Style,
}

#[derive(Clone, Copy)]
struct Selection(usize, usize);
impl Selection {
    fn range(self) -> Range<usize> {
        self.0.min(self.1)..self.0.max(self.1)
    }
}

#[derive(Clone, Copy)]
enum Press {
    Text,
    Word,
    Button(Option<Command>),
}

#[derive(Default)]
struct State {
    enabled: bool,
    selected: Option<Selection>,
    quickbar: bool,
    hover: Option<Command>,
    press: Option<Press>,
    double: Option<(u32, Pt)>,
    runs: Vec<Run>,
    undo: VecDeque<Vec<Run>>,
    redo: Vec<Vec<Run>>,
}

impl State {
    fn clear_selection(&mut self) {
        self.selected = None;
        self.quickbar = false;
        self.press = None;
        self.hover = None;
        self.double = None;
    }

    fn range(&self) -> Option<Range<usize>> {
        self.selected
            .map(Selection::range)
            .filter(|r| !r.is_empty())
    }

    fn applied(&self, command: Command) -> bool {
        let Some(selection) = self.range() else {
            return false;
        };
        let mut edge = selection.start;
        for run in &self.runs {
            if run.range.end <= edge {
                continue;
            }
            if run.range.start > edge || !run.style.matches(command) {
                return false;
            }
            edge = run.range.end;
            if edge >= selection.end {
                return true;
            }
        }
        false
    }

    fn revise(&mut self, redo: bool) {
        if redo {
            if let Some(next) = self.redo.pop() {
                self.undo.push_back(std::mem::replace(&mut self.runs, next));
            }
        } else if let Some(previous) = self.undo.pop_back() {
            self.redo.push(std::mem::replace(&mut self.runs, previous));
        }
        self.quickbar = self.range().is_some();
    }

    fn apply(&mut self, command: Command, length: usize) -> bool {
        let Some(selection) = self.range() else {
            return true;
        };
        let mut next = Vec::new();
        if command == Command::ClearAll {
            self.clear_selection();
        } else {
            // Expand only during an edit, never on paint or pointer movement.
            // Undo entries retain only non-empty contiguous style runs.
            let mut cells = vec![Style::default(); length];
            for run in &self.runs {
                if let Some(slice) = cells.get_mut(run.range.clone()) {
                    slice.fill(run.style);
                }
            }
            let remove = self.applied(command);
            let Some(slice) = cells.get_mut(selection) else {
                return false;
            };
            for style in slice {
                style.patch(command, remove);
            }
            let mut start = 0;
            for group in cells.chunk_by(|a, b| a == b) {
                if group[0] != Style::default() {
                    if next.len() == MAX_RUNS {
                        return false;
                    }
                    next.push(Run {
                        range: start..start + group.len(),
                        style: group[0],
                    });
                }
                start += group.len();
            }
        }
        if next != self.runs {
            if self.undo.len() == HISTORY {
                self.undo.pop_front();
            }
            self.undo.push_back(std::mem::replace(&mut self.runs, next));
            self.redo.clear();
        }
        true
    }

    fn key(&mut self, scene: &Scene, key: u16, effect: &mut Effect) -> bool {
        let held = |v: u16| unsafe { GetKeyState(v as i32) < 0 };
        if held(VK_MENU) || held(VK_LWIN) || held(VK_RWIN) {
            return false;
        }
        let shift = held(VK_SHIFT);
        match (held(VK_CONTROL), key) {
            (true, VK_A) => {
                self.selected = Some(Selection(0, scene.length()));
                self.quickbar = true;
            }
            (true, VK_C) if !shift => {
                let Some(range) = self.range() else {
                    return false;
                };
                effect.copy = Some(scene.copy(range));
                self.quickbar = false;
            }
            (true, VK_Z | VK_Y) => self.revise(shift || key == VK_Y),
            (false, VK_ESCAPE) => {
                if self.quickbar {
                    self.quickbar = false;
                } else if self.range().is_some() {
                    self.clear_selection();
                } else {
                    self.clear_selection();
                    self.enabled = false;
                }
            }
            (_, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN) if shift => {
                let Some(sel) = &mut self.selected else {
                    return false;
                };
                sel.1 = scene.step(sel.1, key);
                self.quickbar = sel.0 != sel.1;
            }
            _ => return false,
        }
        effect.release = self.press.take().is_some() || effect.held;
        effect.repaint = true;
        true
    }

    fn pointer(&mut self, scene: &Scene, msg: u32, wp: usize, p: Pt, effect: &mut Effect) -> bool {
        let bar = self.quickbar.then(|| bar::Bar::new(self, scene)).flatten();
        let on_bar = bar.as_ref().is_some_and(|b| inside(b.area, p));
        let button = bar.as_ref().and_then(|b| b.hit(p));
        match msg {
            WM_SETCURSOR => {
                if button.is_some() {
                    effect.cursor = Some(IDC_HAND);
                } else if matches!(self.press, Some(Press::Text)) || scene.hit(p, false).is_some() {
                    effect.cursor = Some(IDC_IBEAM);
                } else {
                    return false;
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                if on_bar {
                    self.press = Some(Press::Button(button));
                } else if let Some((line, caret)) = scene.hit(p, false) {
                    let now = unsafe { GetMessageTime() } as u32;
                    let triple = self.double.take().is_some_and(|(then, pos)| unsafe {
                        now.wrapping_sub(then) <= GetDoubleClickTime()
                            && (pos.0 - p.0).abs() <= GetSystemMetrics(SM_CXDOUBLECLK)
                            && (pos.1 - p.1).abs() <= GetSystemMetrics(SM_CYDOUBLECLK)
                    });
                    if triple || msg == WM_LBUTTONDBLCLK {
                        self.selected = Some(if triple {
                            scene.line(line)
                        } else {
                            self.double = Some((now, p));
                            scene.word(line, caret)
                        });
                        self.quickbar = true;
                        self.press = Some(Press::Word);
                    } else {
                        let anchor = self.selected.filter(|_| wp & 4 != 0).map_or(caret, |s| s.0);
                        self.selected = Some(Selection(anchor, caret));
                        self.quickbar = false;
                        self.press = Some(Press::Text);
                    }
                } else {
                    effect.repaint = self.selected.is_some();
                    self.clear_selection();
                    return false;
                }
                effect.capture = true;
                effect.repaint = true;
            }
            WM_MOUSEMOVE | WM_LBUTTONUP => {
                if self.hover != button {
                    self.hover = button;
                    effect.repaint = true;
                }
                let Some(press) = self.press else {
                    return on_bar && msg == WM_MOUSEMOVE;
                };
                if !effect.held || (msg == WM_MOUSEMOVE && wp & 1 == 0) {
                    self.press = None;
                    effect.release = effect.held;
                    return true;
                }
                if matches!(press, Press::Text)
                    && let Some((_, end)) = scene.hit(p, true)
                    && let Some(selected) = &mut self.selected
                {
                    effect.repaint |= selected.1 != end;
                    selected.1 = end;
                }
                if msg == WM_LBUTTONUP {
                    self.press = None;
                    effect.release = true;
                    effect.repaint = true;
                    match press {
                        Press::Button(Some(cmd)) if Some(cmd) == button => {
                            if !self.apply(cmd, scene.length()) {
                                effect.limit = true;
                            }
                        }
                        Press::Text | Press::Word => self.quickbar = self.range().is_some(),
                        _ => {}
                    }
                }
            }
            _ => return false,
        }
        true
    }
}

#[derive(Default)]
struct Effect {
    held: bool,
    capture: bool,
    release: bool,
    repaint: bool,
    limit: bool,
    copy: Option<String>,
    cursor: Option<*const u16>,
}

#[derive(Default)]
pub(in crate::surface) struct Marks {
    rows: RefCell<Vec<Row>>,
    state: State,
}
impl Marks {
    pub(super) fn enable(&mut self) {
        self.state.enabled = true;
    }
    pub(super) fn disable(&mut self) {
        self.state.enabled = false;
        self.state.clear_selection();
    }
    pub(super) fn active(&self) -> bool {
        self.state.enabled
    }
    pub(super) fn has_marks(&self) -> bool {
        !self.state.runs.is_empty()
    }
}

pub(in crate::surface) fn event(hwnd: HWND, msg: u32, wp: usize, lp: isize, mut p: Pt) -> bool {
    if !matches!(
        msg,
        WM_KEYDOWN
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_LBUTTONDBLCLK
            | WM_MOUSEMOVE
            | WM_CAPTURECHANGED
            | WM_CANCELMODE
            | WM_KILLFOCUS
            | WM_SETCURSOR
    ) {
        return false;
    }
    if msg == WM_SETCURSOR {
        let mut point = POINT::default();
        if wp != hwnd as usize
            || lp as u16 != HTCLIENT as u16
            || unsafe { GetCursorPos(&mut point) == 0 || ScreenToClient(hwnd, &mut point) == 0 }
        {
            return false;
        }
        p = (point.x, point.y);
    }
    let mut effect = Effect::default();
    let handled = CANVASES.with(|all| {
        let Ok(mut all) = all.try_borrow_mut() else {
            return false;
        };
        let Some(c) = all.get_mut(&hwnd) else {
            return false;
        };
        if !c.pinned || !c.editor.recognition.marks.active() {
            return false;
        }
        if matches!(msg, WM_CAPTURECHANGED | WM_CANCELMODE | WM_KILLFOCUS) {
            let state = &mut c.editor.recognition.marks.state;
            effect.release = state.press.take().is_some() && msg != WM_CAPTURECHANGED;
            effect.repaint = state.hover.take().is_some();
            return false;
        }
        if !c.pass.interactive() || c.editor.busy() || c.editor.pressed.is_some() {
            return false;
        }
        if msg != WM_KEYDOWN
            && c.editor.recognition.marks.state.press.is_none()
            && c.button(p).is_some()
        {
            effect.repaint = c.editor.recognition.marks.state.hover.take().is_some();
            return false;
        }
        if msg == WM_KEYDOWN && unsafe { GetForegroundWindow() != hwnd || GetFocus() != hwnd } {
            return false;
        }
        let image = c.pin_view();
        let view = &mut c.editor.recognition;
        if !view.visible || !view.plain.is_null() || view.loading || view.show_translation {
            return false;
        }
        let Some(result) = &view.result else {
            return false;
        };
        effect.held = unsafe { GetCapture() == hwnd } && view.marks.state.press.is_some();
        let top = controls_bottom(view, c.screen);
        let rows = view.marks.rows.get_mut();
        text::append(rows, result);
        let scene = Scene {
            screen: c.screen,
            top,
            image,
            source: c.selection,
            result,
            rows,
        };
        let state = &mut view.marks.state;
        if msg == WM_KEYDOWN {
            if wp as u16 == VK_ESCAPE && lp & (1 << 30) != 0 {
                return true;
            }
            state.key(&scene, wp as u16, &mut effect)
        } else {
            state.pointer(&scene, msg, wp, p, &mut effect)
        }
    });
    // Capture changes, clipboard ownership and status UI can dispatch nested
    // messages. No canvas borrow survives into any of those operations.
    unsafe {
        if effect.release && GetCapture() == hwnd {
            ReleaseCapture();
        }
        if effect.capture {
            SetCapture(hwnd);
        }
        if let Some(cursor) = effect.cursor {
            SetCursor(LoadCursorW(null_mut(), cursor));
        }
        if effect.repaint {
            InvalidateRect(hwnd, null_mut(), 0);
        }
    }
    if effect.limit {
        notice(hwnd, "标注已达上限，请先清除部分标注");
    }
    if let Some(text) = effect.copy
        && !text.is_empty()
        && let Err(message) = dib::Packed::text(hwnd, &text)
    {
        notice(hwnd, message);
    }
    handled
}

mod paint;
fn controls_bottom(view: &View, screen: Area) -> i32 {
    view.controls(screen)
        .map(|(_, _, r)| r.bottom)
        .max()
        .unwrap_or(0)
}
pub(super) fn paint(
    dc: HDC,
    screen: Area,
    image: Area,
    source: Area,
    result: &ResultText,
    view: &View,
) {
    paint::draw(dc, screen, image, source, result, view, false);
}
pub(super) fn paint_export(dc: HDC, image: Area, result: &ResultText, view: &View) {
    let a = Area {
        x: 0,
        y: 0,
        ..image
    };
    paint::draw(dc, a, a, a, result, view, true);
}
