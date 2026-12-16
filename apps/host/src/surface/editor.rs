//! The editor owns one immutable bitmap. Undo stores only drawing commands
//! and short text revisions. Pins flatten the visible strokes once, on commit.
use super::*;
use unicode_segmentation::UnicodeSegmentation;
#[path = "labels.rs"]
mod labels;

const MAX_EDITS: usize = 2048;
const MAX_POINTS: usize = 65_536;
const MAX_TEXT: usize = 256;
const FULL: &str = "标注已满，可先撤销上一步";

#[cfg(test)]
#[path = "editor_tests.rs"]
mod tests;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Tool {
    #[default]
    Pen,
    Box,
    Arrow,
    Mask,
    Text,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Pick(Tool),
    Undo,
    Redo,
    Copy,
    Save,
    Pin,
    Collect,
    Recognize,
}
const BUTTONS: [(Action, &str); 12] = [
    (Action::Pick(Tool::Pen), "画笔"),
    (Action::Pick(Tool::Box), "矩形"),
    (Action::Pick(Tool::Arrow), "箭头"),
    (Action::Pick(Tool::Mask), "遮挡"),
    (Action::Pick(Tool::Text), "文字"),
    (Action::Undo, "撤销"),
    (Action::Redo, "重做"),
    (Action::Copy, "复制"),
    (Action::Save, "保存"),
    (Action::Pin, "贴图"),
    (Action::Collect, "收图"),
    (Action::Recognize, "收录识字"),
];
enum Edit {
    Ink(Tool, Vec<POINT>),
    Caption(Vec<u16>),
    Move(Option<Pt>),
    Stamp(Option<Pt>, Vec<u16>),
}
impl Edit {
    fn points(&self) -> usize {
        match self {
            Self::Ink(_, p) => p.len(),
            _ => 0,
        }
    }
}
#[derive(Default)]
pub(super) struct Editor {
    changes: Vec<Edit>,
    cursor: usize,
    points: usize,
    pending: Option<u16>,
    drawing: bool,
    text_origin: Option<Pt>,
    placing: Option<(Pt, bool)>,
    pub tool: Tool,
    pub pressed: Option<Action>,
    pub adjusting: Option<resize::Drag>,
    pub pin_gesture: Option<pin::Gesture>,
    pub pin: pin::Info,
    pub copy_start: Option<CopyPress>,
    pub hide_tools: bool,
    pub composing: bool,
    pub status: Option<&'static str>,
}
impl Editor {
    pub fn new_selection(&mut self) {
        *self = Self {
            tool: self.tool,
            ..Self::default()
        };
    }

    pub fn marked(&self) -> bool {
        self.cursor != 0 || self.pending.is_some()
    }
    pub fn busy(&self) -> bool {
        self.drawing
            || self.placing.is_some()
            || self.pressed.is_some()
            || self.adjusting.is_some()
            || self.pin_gesture.is_some()
    }
    fn push(&mut self, edit: Edit) -> bool {
        if self.cursor >= MAX_EDITS || self.points + edit.points() > MAX_POINTS {
            self.status = Some(FULL);
            return false;
        }
        self.changes.truncate(self.cursor);
        self.points += edit.points();
        self.changes.push(edit);
        self.cursor += 1;
        self.status = None;
        true
    }
    pub fn begin(&mut self, p: Pt) {
        debug_assert!(self.tool != Tool::Text);
        self.pending = None;
        let a = POINT { x: p.0, y: p.1 };
        let b = POINT { x: p.0 + 1, ..a };
        self.drawing = self.push(Edit::Ink(self.tool, vec![a, b]));
    }
    pub fn extend(&mut self, p: Pt, done: bool) -> bool {
        if !self.drawing {
            return false;
        }
        self.drawing = !done;
        let Edit::Ink(tool, path) = &mut self.changes[self.cursor - 1] else {
            return false;
        };
        let tip = POINT { x: p.0, y: p.1 };
        if *tool != Tool::Pen {
            path[1] = tip;
        } else if path.last().is_some_and(|last| (last.x, last.y) != p) {
            if self.points == MAX_POINTS {
                self.status = Some(FULL);
                self.drawing = false;
            } else {
                path.push(tip);
                self.points += 1;
            }
        }
        true
    }
    pub fn cancel(&mut self) {
        self.pressed = None;
        self.copy_start = None;
        self.pending = None;
        self.drawing = false;
        self.placing = None;
        self.adjusting = None;
        // The native move loop owns its guard until WM_NCLBUTTONDOWN returns.
        if self.pin_gesture == Some(pin::Gesture::Pass) {
            self.pin_gesture = None;
        }
    }
    pub fn revise(&mut self, redo: bool, caption: &mut Vec<u16>) {
        if self.busy() {
            return;
        }
        self.pending = None;
        let index = if redo {
            self.cursor
        } else if let Some(i) = self.cursor.checked_sub(1) {
            i
        } else {
            return;
        };
        let Some(change) = self.changes.get_mut(index) else {
            return;
        };
        if redo {
            self.cursor += 1;
            self.points += change.points();
        } else {
            self.cursor -= 1;
            self.points -= change.points();
        }
        match change {
            Edit::Caption(saved) => std::mem::swap(caption, saved),
            Edit::Move(origin) => std::mem::swap(&mut self.text_origin, origin),
            Edit::Stamp(origin, saved) => {
                std::mem::swap(&mut self.text_origin, origin);
                std::mem::swap(caption, saved);
            }
            Edit::Ink(..) => {}
        }
        self.status = None;
    }
    pub fn text(&mut self, caption: &mut Vec<u16>, key: usize) {
        if self.busy() {
            return;
        }
        let high = self.pending.take();
        let Ok(unit) = u16::try_from(key) else { return };
        let mut next = caption.clone();
        match unit {
            8 => {
                if high.is_some() || next.is_empty() {
                    return;
                }
                // WM_CHAR delivers UTF-16 units. Delete the entire final
                // grapheme as one revision, preserving its exact spelling.
                let Ok(text) = String::from_utf16(&next) else {
                    return;
                };
                let Some(last) = text.graphemes(true).next_back() else {
                    return;
                };
                next.truncate(next.len() - last.encode_utf16().count());
            }
            0xd800..=0xdbff => {
                self.pending = Some(unit);
                return;
            }
            0xdc00..=0xdfff => {
                let Some(high) = high else { return };
                next.extend([high, unit]);
            }
            0..=31 | 127 => return,
            _ => next.push(unit),
        }
        if next.len() > MAX_TEXT {
            self.status = Some("文字已满，无法继续输入");
        } else if self.push(Edit::Caption(caption.clone())) {
            *caption = next;
        }
    }
    pub fn paint(&self, dc: HDC, a: Area, crop: bool, caption: &[u16]) -> bool {
        let caret = !crop && !self.hide_tools && self.tool == Tool::Text;
        if self.cursor == 0 && caption.is_empty() && !caret {
            return true;
        }
        unsafe {
            let saved = SaveDC(dc);
            if saved == 0 {
                return false;
            }
            let pen = if self.points == 0 {
                null_mut()
            } else {
                CreatePen(PS_SOLID, 4, 0x1644cd)
            };
            let active = &self.changes[..self.cursor];
            let ok = (self.points == 0 || (!pen.is_null()
                && !SelectObject(dc, pen).is_null()
                && !SelectObject(dc, GetStockObject(NULL_BRUSH)).is_null()))
                && (!crop || SetViewportOrgEx(dc, -a.x, -a.y, null_mut()) != 0)
                && IntersectClipRect(dc, a.x, a.y, a.x + a.w, a.y + a.h) > 1
                && active.iter().all(|op| match op {
                    Edit::Ink(Tool::Mask, _) => true,
                    Edit::Ink(tool, path) => {
                        let (p, q) = (path[0], path[1]);
                        match tool {
                            Tool::Mask | Tool::Text => false,
                            Tool::Pen => Polyline(dc, path.as_ptr(), path.len() as i32) != 0,
                            Tool::Box => {
                                Rectangle(
                                    dc,
                                    p.x.min(q.x),
                                    p.y.min(q.y),
                                    p.x.max(q.x) + 1,
                                    p.y.max(q.y) + 1,
                                ) != 0
                            }
                            Tool::Arrow => {
                                let (dx, dy) = ((q.x - p.x) as f64, (q.y - p.y) as f64);
                                let scale = (15. / dx.hypot(dy).max(1.)).min(0.6);
                                let wing = |side: f64| POINT {
                                    x: q.x - ((dx + side * dy) * scale).round() as i32,
                                    y: q.y - ((dy - side * dx) * scale).round() as i32,
                                };
                                let arrow = [p, q, wing(0.5), q, wing(-0.5)];
                                Polyline(dc, arrow.as_ptr(), arrow.len() as i32) != 0
                            }
                        }
                    },
                    _ => true,
                })
                && self.paint_labels(dc, a, caption, caret)
                // A mask must cover *all* annotations, even later text and ink.
                && active.iter().all(|op| {
                    let Edit::Ink(Tool::Mask, path) = op else { return true };
                    let (p, q) = (path[0], path[1]);
                    let mask = RECT {
                        left: p.x.min(q.x),
                        top: p.y.min(q.y),
                        right: p.x.max(q.x) + 1,
                        bottom: p.y.max(q.y) + 1,
                    };
                    FillRect(dc, &mask, GetStockObject(BLACK_BRUSH)) != 0
                });
            let restored = RestoreDC(dc, saved) != 0;
            if !pen.is_null() {
                DeleteObject(pen);
            }
            ok && restored
        }
    }
}

#[test]
fn keyboard_a_caption_backspace() {
    let mut editor = Editor::default();
    let mut caption = vec!['中' as u16];
    for cluster in ["e\u{301}", "禰\u{e0100}", "✈\u{fe0f}", "👩🏽\u{200d}💻"] {
        for unit in cluster.encode_utf16() {
            editor.text(&mut caption, unit.into());
        }
        let before = caption.clone();
        let revisions = editor.cursor;
        editor.text(&mut caption, 8);
        assert_eq!(caption, ['中' as u16]);
        assert_eq!(editor.cursor, revisions + 1);
        editor.revise(false, &mut caption);
        assert_eq!(caption, before);
        editor.revise(true, &mut caption);
        assert_eq!(caption, ['中' as u16]);
    }
}

// Use the same physical bounds for painting and hit testing. Reserve no
// part of the saved bitmap for controls, even on a full-screen selection.
pub(super) fn buttons(a: Area, screen: Area) -> impl Iterator<Item = (Action, &'static str, RECT)> {
    // The four-character label gets two slots. Fit small screens as a unit.
    let slots = BUTTONS.len() as i32 + 1;
    let w = 54.min((screen.w - 16).max(0) / slots);
    let width = w * slots;
    let x = (a.x + a.w - width).clamp(8, (screen.w - width - 8).max(8));
    let y = if a.y + a.h + 56 <= screen.h {
        a.y + a.h + 8
    } else if a.y >= 56 {
        a.y - 48
    } else {
        (screen.h - 48).max(0)
    };
    BUTTONS.into_iter().scan(x, move |left, (action, label)| {
        let right = *left
            + if action == Action::Recognize {
                2 * w
            } else {
                w
            };
        let rect = RECT {
            left: *left,
            top: y,
            right,
            bottom: y + 40,
        };
        *left = right;
        Some((action, label, rect))
    })
}
impl Canvas {
    pub(super) fn button(&self, (x, y): Pt) -> Option<Action> {
        if self.pinned || !self.editing || self.editor.hide_tools {
            return None;
        }
        buttons(self.selection, self.screen).find_map(|(action, _, r)| {
            ((r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y)).then_some(action)
        })
    }
    pub(super) fn toolbar(&self, dc: HDC) {
        if self.pinned || !self.editing || self.editor.hide_tools || self.editor.adjusting.is_some()
        {
            return;
        }
        unsafe {
            let saved = SaveDC(dc);
            if saved == 0 {
                return;
            }
            dib::select_caption_font(dc);
            SetBkMode(dc, TRANSPARENT as _);
            for (action, label, mut r) in buttons(self.selection, self.screen) {
                let selected = action == Action::Pick(self.editor.tool);
                let disabled = matches!(action, Action::Undo) && self.editor.cursor == 0
                    || matches!(action, Action::Redo)
                        && self.editor.cursor == self.editor.changes.len()
                    || transfer(action) && session::waiting();
                SetDCBrushColor(
                    dc,
                    if selected {
                        0x47c8ff
                    } else if action == Action::Pin {
                        0xbc5619
                    } else {
                        0x35271c
                    },
                );
                FillRect(dc, &r, GetStockObject(DC_BRUSH));
                SetTextColor(
                    dc,
                    if selected {
                        0x35271c
                    } else if disabled {
                        0x978674
                    } else {
                        0xffffff
                    },
                );
                let mut label = wide(label);
                DrawTextW(
                    dc,
                    label.as_mut_ptr(),
                    -1,
                    &mut r,
                    DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
                );
            }
            RestoreDC(dc, saved);
        }
    }
}
