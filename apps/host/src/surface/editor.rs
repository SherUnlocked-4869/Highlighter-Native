//! The editor owns one immutable bitmap. Undo stores only drawing commands
//! and short text revisions. Pins flatten the visible strokes once, on commit.
use super::*;
use unicode_segmentation::UnicodeSegmentation;
#[path = "labels.rs"]
mod labels;

// The original carries numbering only within the running session. A new
// capture starts at one when the preference is off, including after restart.
thread_local! { static SERIAL: std::cell::Cell<u32> = const { std::cell::Cell::new(0) }; }
const MAX_EDITS: usize = 2048;
const MAX_POINTS: usize = 65_536;
const MAX_TEXT: usize = 256;
const FULL: &str = "标注已满，可先撤销上一步";

#[cfg(test)]
#[path = "editor_tests.rs"]
mod tests;

mod brush_cursor;
mod damage;
mod layers;
mod mosaic;
mod objects;
mod paint;
mod patch;
#[cfg(test)]
pub(super) use patch::pin_strip;
mod toolbar;
pub(crate) use toolbar::text::Text as UiText;
pub(super) mod watermark;
use objects::{Drag, Shape, Style};
use std::rc::Rc;
pub(super) use toolbar::{
    chooser, hex, icons as panel_icons, menu, palette, pin_menu, round, select_toolbar_font,
};

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub(super) enum Tool {
    #[default]
    Select,
    Pen,
    Box,
    Ellipse,
    Arrow,
    Line,
    Highlight,
    Mosaic,
    Mask,
    Text,
    Serial,
    Lens,
    Watermark,
}
impl Tool {
    fn brush(self) -> bool {
        matches!(self, Self::Pen | Self::Highlight | Self::Mosaic)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Parameter {
    Fill(u8),
    Dash(u8),
    Radius(i32),
    StartHead,
    EndHead,
    Alpha(u8),
    Bold,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Choices {
    Drawing,
    Line,
    Shape,
    Ends,
    Opacity,
    Style,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Pick(Tool),
    Undo,
    Redo,
    Copy,
    Save,
    SavePng,
    SaveCopy,
    Pin,
    LivePin,
    Long,
    RecordRegion,
    Qr,
    Document,
    ConvertMenu,
    Convert(bool),
    Collect,
    Recognize,
    Privacy,
    ReviewCopy,
    Ocr,
    Proofread,
    Translate,
    ImageTranslate,
    Annotate,
    ScanText,
    CopyMarked,
    SaveMarked,
    CopyText,
    PlainText,
    OriginalImage,
    InlineTranslation,
    ImageScale,
    UnshownText,
    HideText,
    Palette,
    Color(u32),
    Width(i32),
    Param(Parameter),
    SkipHistory,
    Delete,
    Layer(i32),
    Arrange,
    More,
    Options(Choices),
    Close,
    Sample,
    Compare,
    CopyContrast,
    Measure,
    PinCopy,
    OutputStyle,
    Split,
    Pdf,
    Table,
    Todo,
}

// A change swaps with its inverse. Moving or styling a stroke shares the
// original path. Only a new path consumes the point budget.
enum Edit {
    Insert(usize, Shape),
    Append(Vec<Shape>),
    Truncate(usize),
    Remove(usize),
    Replace(usize, Shape),
    Layer(usize, usize),
    Finish(output_style::Style),
}
impl Edit {
    fn swap(
        self,
        objects: &mut Vec<Shape>,
        output: &mut output_style::Style,
        selected: Option<usize>,
    ) -> (Self, Option<usize>) {
        match self {
            Self::Finish(next) => (Self::Finish(std::mem::replace(output, next)), selected),
            Self::Append(batch) => {
                let start = objects.len();
                objects.extend(batch);
                (Self::Truncate(start), None)
            }
            Self::Truncate(start) => (Self::Append(objects.split_off(start)), None),
            Self::Insert(i, item) => {
                objects.insert(i, item);
                (Self::Remove(i), Some(i))
            }
            Self::Remove(i) => (Self::Insert(i, objects.remove(i)), None),
            Self::Replace(i, item) => {
                let old = std::mem::replace(&mut objects[i], item);
                (Self::Replace(i, old), Some(i))
            }
            Self::Layer(from, to) => {
                let item = objects.remove(from);
                objects.insert(to, item);
                (Self::Layer(to, from), Some(to))
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Editor {
    items: Vec<Shape>,
    undo: Vec<Edit>,
    cursor: usize,
    last_nudge: Option<(usize, std::time::Instant)>,
    redo: Vec<Edit>,
    points: usize,
    style: Style,
    next_serial: u32,
    selected: Option<usize>,
    drag: Option<Drag>,
    draft: Option<Shape>,
    watermark: Option<Shape>,
    watermark_suffix: Vec<u16>,
    water_controls: watermark::Controls,
    pending: Option<u16>,
    text_origin: Option<Pt>,
    placing: Option<Pt>,
    pub tool: Tool,
    pub whiteboard: bool,
    pub auto_action: Option<Action>,
    pub(super) tray_click: Option<crate::tray::FollowUp>,
    pub fast_save: Option<bool>,
    pub skip_history: bool,
    pub skip_history_locked: bool,
    width_wheel: i32,
    pub pressed: Option<Action>,
    pub hover_tool: Option<Action>,
    keyboard_tool: Option<Action>,
    pub(super) chooser: Option<Box<chooser::Panel>>,
    menu_click: bool,
    swallow_up: bool,
    pub strip_dpi: i32,
    pub toolbar_theme: platform_win::appearance::ToolbarTheme,
    pub overlay: crate::settings::mask::Overlay,
    pub(super) hidden_home: Option<crate::home::HiddenHome>,
    pub pointer: Option<pointer::Pointer>,
    brush_cursors: RefCell<[Option<brush_cursor::Cursor>; 2]>,
    strip_cache: RefCell<Option<toolbar::CachedStrip>>,
    pub(super) palette: Option<Box<palette::Panel>>,
    palette_click: bool,
    patch: Option<patch::Buffer>,
    pub adjusting: Option<resize::Drag>,
    pub pin_gesture: Option<pin::Gesture>,
    pub pin: pin::Info,
    pub recognition: ocr::View,
    pub(super) privacy: Option<Box<privacy::Job>>,
    pub copy_start: Option<CopyPress>,
    pub hide_tools: bool,
    pub composing: bool,
    pub status: Option<&'static str>,
    pub sampling: Option<probe::State>,
    pub pin_press: Option<std::time::Instant>,
    pub pin_context: bool,
    pub show_picker: bool,
    pub simple_toolbar: bool,
    pub pinned_tools: crate::settings::pinned_tools::Slots,
    pub output: output_style::Style,
    pub(super) delivery: drafts::Delivery,
    pub document: Option<reannotate::Document>,
    pub reedit: Option<reannotate::Session>,
}

impl Editor {
    pub(super) fn flat_pin(&self) -> bool {
        self.items.is_empty()
            && self.watermark.is_none()
            && !self.output.enabled
            && !self.whiteboard
            && !self.composing
            && !self.busy()
            && self.pointer.is_none()
            && self.reedit.is_none()
            && self.document.is_none()
    }

    pub fn can_restore_objects(&self) -> bool {
        self.items.len() + usize::from(self.watermark.is_some()) <= 2000
            && !self
                .items
                .iter()
                .any(|s| matches!(s.tool, Tool::Mask | Tool::Mosaic))
    }

    pub fn restore_objects(&mut self, source: &Self, crop: Area) {
        self.items = source.items.clone();
        self.items.extend(source.watermark.iter().cloned());
        for item in &mut self.items {
            // Paths use base-relative coordinates and are shared by undo
            // revisions. The displayed box and movable lens are absolute.
            item.rect.x -= crop.x;
            item.rect.y -= crop.y;
            if let Some(p) = &mut item.lens {
                p.0 -= crop.x;
                p.1 -= crop.y;
            }
        }
        self.points = self.items.iter().map(Shape::point_cost).sum();
        self.next_serial = source.next_serial;
        self.style = source.style;
    }

    pub fn new_selection(&mut self) {
        *self = Self {
            tool: self.tool,
            whiteboard: self.whiteboard,
            style: self.style,
            show_picker: self.show_picker,
            simple_toolbar: self.simple_toolbar,
            pinned_tools: self.pinned_tools,
            strip_dpi: self.strip_dpi,
            toolbar_theme: self.toolbar_theme,
            output: self.output,
            delivery: self.delivery,
            auto_action: self.auto_action,
            fast_save: self.fast_save,
            skip_history: self.skip_history,
            skip_history_locked: self.skip_history_locked,
            // Changing the crop (including F6 and arrow keys) is still the
            // same capture. Only finishing it may reveal the home window.
            hidden_home: self.hidden_home.take(),
            pointer: self.pointer.take(),
            brush_cursors: std::mem::take(&mut self.brush_cursors),
            ..Self::default()
        };
    }

    pub fn marked(&self) -> bool {
        !self.items.is_empty()
            || self.pending.is_some()
            || self.draft.is_some()
            || self.watermark.is_some()
    }

    pub fn busy(&self) -> bool {
        self.privacy.is_some()
            || self.draft.is_some()
            || self.drag.is_some()
            || self.placing.is_some()
            || self.pressed.is_some()
            || self.adjusting.is_some()
            || self.pin_gesture.is_some()
            || self.pin_context
    }

    // Reopened documents start with a fresh undo stack. Their existing
    // objects still count, but may be changed or deleted at the limit.
    fn can_insert(&mut self) -> bool {
        if self.items.len() >= MAX_EDITS {
            self.status = Some("标注已满，请先删除部分标注");
            return false;
        }
        true
    }

    fn commit(&mut self, edit: Edit) -> bool {
        if matches!(edit, Edit::Insert(..)) && !self.can_insert() {
            return false;
        }
        if self.undo.len() >= MAX_EDITS {
            self.status = Some(FULL);
            return false;
        }
        self.last_nudge = None;
        let (inverse, selected) = edit.swap(&mut self.items, &mut self.output, self.selected);
        self.redo.clear();
        self.selected = selected;
        self.undo.push(inverse);
        self.cursor = self.undo.len();
        self.status = None;
        true
    }

    pub(super) fn redact(&mut self, regions: &[Area]) -> Result<(), &'static str> {
        if regions.is_empty() {
            return Err("未发现匹配项，请手动复核");
        }
        if regions.len() > MAX_EDITS - self.items.len()
            || self.points + 2 * regions.len() > MAX_POINTS
            || self.undo.len() >= MAX_EDITS
        {
            return Err(FULL);
        }
        let batch = regions
            .iter()
            .map(|&r| {
                let mut item = Shape::new(Tool::Mask, Style::default(), (r.x, r.y));
                item.privacy = true;
                item.rect = r;
                item.base = r;
                Rc::make_mut(&mut item.path)[1] = (r.x + r.w - 1, r.y + r.h - 1);
                item
            })
            .collect();
        if !self.commit(Edit::Append(batch)) {
            return Err(FULL);
        }
        self.points += 2 * regions.len();
        self.pick(Tool::Select);
        Ok(())
    }

    pub fn start_watermark(&mut self, crop: Area) {
        self.pick(Tool::Watermark);
        let mut defaults = crate::settings::watermark::Watermark::read();
        defaults.opacity = defaults.opacity.clamp(5, 100);
        self.water_controls = Default::default();
        self.preview_watermark(crop, &defaults);
    }

    fn preview_watermark(&mut self, crop: Area, defaults: &crate::settings::watermark::Watermark) {
        self.style.grid = defaults.grid;
        self.style.alpha = defaults.opacity;
        self.style.color = defaults.color;
        // Capture the time once, including for a date-only watermark.
        if defaults.date != !self.watermark_suffix.is_empty() {
            self.watermark_suffix = defaults.suffix();
        }
        let mut item = Shape::new(Tool::Watermark, self.drawing_style(), (crop.x, crop.y));
        item.rect = crop;
        item.text.extend(defaults.content.trim().encode_utf16());
        item.text.extend_from_slice(&self.watermark_suffix);
        self.watermark = (!item.text.is_empty()).then_some(item);
        self.status = None;
    }

    fn watermark_settings(&self) -> crate::settings::watermark::Watermark {
        let base = self
            .watermark
            .as_ref()
            .map(|item| {
                item.text
                    .strip_suffix(self.watermark_suffix.as_slice())
                    .unwrap_or(&item.text)
            })
            .unwrap_or_default();
        crate::settings::watermark::Watermark {
            content: String::from_utf16_lossy(base),
            grid: self.style.grid,
            opacity: self.style.alpha,
            date: !self.watermark_suffix.is_empty(),
            color: self.style.color,
        }
    }

    pub fn apply_watermark(&mut self) {
        if self.watermark.is_none() || !self.can_insert() {
            return;
        }
        if self.undo.len() >= MAX_EDITS {
            self.status = Some(FULL);
        } else {
            let defaults = self.watermark_settings();
            let Some(item) = self.watermark.take() else {
                return;
            };
            self.commit(Edit::Insert(self.items.len(), item));
            self.pick(Tool::Select);
            if defaults.save().is_err() {
                self.status = Some("已应用水印，未能保存默认值");
            }
        }
    }

    pub fn finish_style(&mut self, style: output_style::Style) {
        if style != self.output {
            self.commit(Edit::Finish(style));
        }
    }

    pub fn pick(&mut self, tool: Tool) {
        self.watermark = None;
        self.watermark_suffix.clear();
        self.sampling = None;
        self.pending = None;
        self.last_nudge = None;
        self.selected = None;
        self.text_origin = None;
        self.tool = tool;
        self.width_wheel = 0;
        if tool != Tool::Select {
            self.style = Style::load(tool);
        }
        self.status = match tool {
            Tool::Watermark => Some("输入水印文字，回车完成"),
            Tool::Lens => Some("拖选需要放大的区域，选择工具可移动放大框"),
            _ => None,
        };
    }

    pub fn begin(&mut self, p: Pt) {
        self.pending = None;
        if matches!(self.tool, Tool::Select | Tool::Text | Tool::Watermark) {
            return;
        }
        if !self.can_insert() {
            return;
        }
        if (self.tool != Tool::Serial && self.points + 2 > MAX_POINTS)
            || self.undo.len() >= MAX_EDITS
        {
            self.status = Some(FULL);
            return;
        }
        let mut item = Shape::new(self.tool, self.drawing_style(), p);
        if self.tool == Tool::Serial {
            if crate::settings::enabled(crate::settings::KEEP_SERIAL) {
                self.next_serial = SERIAL.get().max(self.next_serial).saturating_add(1);
                SERIAL.set(self.next_serial);
            } else {
                self.next_serial = self.next_serial.saturating_add(1);
            }
            item.text = self.next_serial.to_string().encode_utf16().collect();
            let radius = item.style.serial_radius();
            item.rect = Area {
                x: p.0 - radius,
                y: p.1 - radius,
                w: 2 * radius + 1,
                h: 2 * radius + 1,
            };
            self.commit(Edit::Insert(self.items.len(), item));
            self.selected = None;
            return;
        }
        self.draft = Some(item);
    }

    pub fn previewing_annotation(&self) -> bool {
        self.draft.is_some() || self.moving()
    }

    pub fn extend(&mut self, p: Pt, done: bool) -> bool {
        let Some(item) = &mut self.draft else {
            return false;
        };
        if !done
            && (item.path.last() == Some(&p)
                || (item.tool.brush() && self.points + item.path.len() >= MAX_POINTS))
        {
            return false;
        }
        let path = Rc::make_mut(&mut item.path);
        if item.tool.brush() {
            if path.last().copied() != Some(p) && self.points + path.len() < MAX_POINTS {
                path.push(p);
                item.base = objects::include(item.base, p);
            }
        } else {
            path[1] = p;
            item.base = objects::include(objects::dot(path[0]), p);
        }
        item.rect = item.base;
        if done {
            let item = self.draft.take().unwrap();
            let n = item.path.len();
            if self.commit(Edit::Insert(self.items.len(), item)) {
                self.points += n;
                self.selected = None;
            }
        }
        true
    }

    pub fn edit_text(&mut self, p: Pt, crop: Area) -> bool {
        if self.tool != Tool::Select || self.busy() || self.composing {
            return false;
        }
        self.select(p, crop);
        self.drag = None;
        if self.current().is_some_and(|s| s.tool == Tool::Text) {
            self.tool = Tool::Text;
            self.style = Style::load(Tool::Text);
            self.pending = None;
            return true;
        }
        false
    }

    pub fn nudge(&mut self, key: u16, fast: bool, crop: Area) -> bool {
        if self.busy() || self.tool != Tool::Select {
            return false;
        }
        let Some(i) = self.selected else {
            return false;
        };
        let step = if fast { 10 } else { 1 };
        let (dx, dy) = match key {
            VK_LEFT => (-step, 0),
            VK_RIGHT => (step, 0),
            VK_UP => (0, -step),
            VK_DOWN => (0, step),
            _ => return false,
        };
        let mut item = self.items[i].clone();
        let r = &mut item.rect;
        r.x = (r.x + dx).clamp(crop.x, crop.x + (crop.w - r.w).max(0));
        r.y = (r.y + dy).clamp(crop.y, crop.y + (crop.h - r.h).max(0));
        if *r != self.items[i].rect {
            if self
                .last_nudge
                .is_some_and(|(index, when)| index == i && when.elapsed().as_millis() < 500)
            {
                self.items[i] = item;
            } else if !self.commit(Edit::Replace(i, item)) {
                return true;
            }
            self.last_nudge = Some((i, std::time::Instant::now()));
        }
        true
    }

    pub fn escape(&mut self) -> bool {
        if self.sampling.take().is_some() {
            self.hide_tools = false;
            return true;
        }
        if self.busy() {
            self.cancel();
        } else if self.tool == Tool::Watermark
            || (self.direct_toolbar() && self.tool != Tool::Select)
        {
            self.pick(Tool::Select);
        } else if self.selected.take().is_none() {
            return false;
        }
        true
    }

    pub fn cancel(&mut self) {
        self.pressed = None;
        self.copy_start = None;
        self.pending = None;
        self.draft = None;
        self.drag = None;
        self.placing = None;
        self.adjusting = None;
        self.pin_press = None;
        self.pin_context = false;
        if self.pin_gesture == Some(pin::Gesture::Pass) {
            self.pin_gesture = None;
        }
    }

    pub fn revise(&mut self, redo: bool, caption: &mut Vec<u16>) {
        if self.busy() || self.tool == Tool::Watermark {
            return;
        }
        self.last_nudge = None;
        self.pending = None;
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let Some(edit) = from.pop() else { return };
        // Deleting an object retains its path for undo. Only reversing or
        // replaying the original creation changes the retained point budget.
        match &edit {
            Edit::Append(batch) => {
                self.points += batch.iter().map(Shape::point_cost).sum::<usize>()
            }
            Edit::Truncate(start) => {
                self.points -= self.items[*start..]
                    .iter()
                    .map(Shape::point_cost)
                    .sum::<usize>()
            }
            Edit::Insert(_, item) if redo => self.points += item.point_cost(),
            Edit::Remove(i) if !redo => {
                self.points = self.points.saturating_sub(self.items[*i].point_cost())
            }
            _ => {}
        }
        let (inverse, selected) = edit.swap(&mut self.items, &mut self.output, self.selected);
        to.push(inverse);
        self.cursor = self.undo.len();
        self.selected = selected;
        self.text_origin = None;
        caption.clear();
        if let Some(item) = self.current().filter(|item| item.tool == Tool::Text) {
            caption.extend_from_slice(&item.text);
        }
        self.status = None;
    }
}

#[test]
fn keyboard_a_caption_backspace() {
    let mut editor = Editor::default();
    let mut caption = Vec::new();
    editor.text(&mut caption, '中' as usize);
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

#[cfg(test)]
pub(super) use toolbar::buttons;
