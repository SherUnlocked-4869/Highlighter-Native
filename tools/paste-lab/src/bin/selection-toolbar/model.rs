pub(super) use platform_win::selection::Target;
use platform_win::selection::{Tool, ToolbarSettings};
use std::sync::OnceLock;
#[path = "units.rs"]
pub(super) mod units;

// A toolbar process handles a single selection. Labels stay bound to its
// validated snapshot for both hit testing and painting.
static CUSTOM: OnceLock<Vec<(Tool, String, usize)>> = OnceLock::new();

pub(super) fn install_custom(buttons: Vec<(Tool, String, usize)>) -> Option<()> {
    CUSTOM.set(buttons).ok()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Area(pub i32, pub i32, pub i32, pub i32);

impl Area {
    pub fn contains(self, other: Self) -> bool {
        self.0 <= other.0
            && self.1 <= other.1
            && self.2 >= other.2
            && self.3 >= other.3
            && other.0 < other.2
            && other.1 < other.3
    }

    pub fn selection(self, rectangles: &[[f64; 4]]) -> Option<Self> {
        let mut bounds = Self(self.2, self.3, self.0, self.1);
        for &[x, y, w, h] in rectangles {
            if ![x, y, w, h].into_iter().all(f64::is_finite)
                || w <= 0.
                || h <= 0.
                || x < self.0 as f64
                || y < self.1 as f64
                || x + w > self.2 as f64
                || y + h > self.3 as f64
            {
                return None;
            }
            bounds.0 = bounds.0.min(x.floor() as i32);
            bounds.1 = bounds.1.min(y.floor() as i32);
            bounds.2 = bounds.2.max((x + w).ceil() as i32);
            bounds.3 = bounds.3.max((y + h).ceil() as i32);
        }
        self.contains(bounds).then_some(bounds)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Action {
    Copy,
    Convert(u8),
    Search,
    Translate,
    ImageTranslate,
    Explain,
    Custom(Tool),
    Open,
    SingleLine,
    Lookup,
    Collect,
    Todo,
    Close,
}

pub(super) fn selected(units: &[u16]) -> Option<String> {
    if units.len() > 4096 || units.contains(&0) {
        return None;
    }
    let text = String::from_utf16(units).ok()?;
    (!text.trim().is_empty()).then_some(text)
}

impl Action {
    // Keep the user's order. Only mark the boundary between regular actions
    // and translation / custom assistants when they share a row.
    pub fn separate_from(self, previous: Self) -> bool {
        let assistant = |action: Self| {
            matches!(
                action,
                Self::Translate | Self::ImageTranslate | Self::Explain | Self::Custom(_)
            )
        };
        assistant(self) != assistant(previous)
    }

    pub fn answer(self) -> Option<Tool> {
        match self {
            Self::Translate => Some(Tool::Translate),
            Self::Explain => Some(Tool::Explain),
            Self::Custom(tool) => Some(tool),
            _ => None,
        }
    }

    pub fn uses_panel(self) -> bool {
        matches!(
            self,
            Self::Search
                | Self::Translate
                | Self::ImageTranslate
                | Self::Explain
                | Self::Custom(_)
                | Self::Open
                | Self::Lookup
                | Self::Collect
                | Self::Todo
        )
    }

    pub fn text(self, selection: &str) -> Option<String> {
        match self {
            Self::Copy => Some(selection.to_owned()),
            Self::Convert(i) => Some(units::choices(selection)?.get(i as usize)?.text()),
            Self::SingleLine => Some(
                selection
                    .split(['\r', '\n', '\u{85}', '\u{2028}', '\u{2029}'])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            // Panel actions never fall through to a clipboard operation.
            Self::Search
            | Self::Translate
            | Self::ImageTranslate
            | Self::Explain
            | Self::Custom(_)
            | Self::Open
            | Self::Lookup
            | Self::Collect
            | Self::Todo
            | Self::Close => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Anchor {
    pub start_bottom: i32,
    pub end_right: i32,
    pub end_bottom: i32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Layout {
    dpi: i32,
    connected: bool,
    button_height: i32,
    wrap_at: i32,
    options: usize,
    anchor: Option<Anchor>,
    preview_lines: usize,
    preview_width: i32,
    conversions: Option<([units::Label; 2], i32)>,
}
impl Layout {
    const INSET: i32 = 6;

    pub const fn new(dpi: i32, connected: bool) -> Self {
        Self {
            dpi,
            connected,
            button_height: 34,
            wrap_at: i32::MAX,
            options: 0,
            anchor: None,
            preview_lines: 0,
            preview_width: 0,
            conversions: None,
        }
    }

    pub fn px(self, dip: i32) -> i32 {
        (dip * self.dpi + 48) / 96
    }

    pub fn with_options(self, options: usize) -> Self {
        Self { options, ..self }
    }
    pub fn with_button_height(self, button_height: i32) -> Self {
        Self {
            button_height,
            ..self
        }
    }
    pub fn with_anchor(self, anchor: Option<Anchor>) -> Self {
        Self { anchor, ..self }
    }

    pub fn with_preview(self, preview_lines: usize, text_width: i32) -> Self {
        Self {
            preview_lines,
            preview_width: text_width + self.px(68),
            ..self
        }
    }

    pub fn preview_height(self) -> i32 {
        if self.preview_lines == 0 {
            0
        } else {
            self.px(12 + self.preview_lines as i32 * 19)
        }
    }

    pub fn width(self) -> i32 {
        let buttons =
            self.buttons().map(|(_, area, _)| area.2).max().unwrap_or(0) + self.px(Self::INSET);
        let values = self
            .conversions
            .map_or(0, |(_, w)| 2 * w + self.px(2 * Self::INSET + 6));
        buttons.max(self.preview_width).max(values)
    }
    pub fn height(self) -> i32 {
        self.buttons().map(|(_, area, _)| area.3).max().unwrap_or(0)
            + self.px(Self::INSET)
            + self.preview_height()
            + if self.conversions.is_some() {
                self.px(self.button_height + 6)
            } else {
                0
            }
    }

    /// Supplement an already fitted layout. Do not wrap or move any original
    /// button within the strip in order to accommodate a conversion.
    pub fn with_conversions(
        self,
        work: Area,
        selection: Area,
        labels: [units::Label; 2],
        widest: i32,
    ) -> Option<(Self, Area)> {
        if !(1..=self.px(540)).contains(&widest)
            || !self.buttons().any(|(a, _, _)| a == Action::Copy)
        {
            return None;
        }
        let layout = Self {
            conversions: Some((labels, widest + self.px(44))),
            ..self
        };
        let area = layout.position(work, selection)?;
        (!super::intersects(area, selection)).then_some((layout, area))
    }

    pub fn conversions(self) -> impl Iterator<Item = (Action, Area, units::Label)> {
        self.conversions
            .into_iter()
            .flat_map(move |(labels, width)| {
                let gap = self.px(6);
                let left = (self.width() - 2 * width - gap) / 2;
                let bottom = self.height() - self.preview_height() - self.px(Self::INSET);
                let top = bottom - self.px(self.button_height);
                labels.into_iter().enumerate().map(move |(i, text)| {
                    let x = left + i as i32 * (width + gap);
                    (
                        Action::Convert(i as u8),
                        Area(x, top, x + width, bottom),
                        text,
                    )
                })
            })
    }

    pub fn fit(self, work: Area, selection: Area) -> Option<(Self, Area)> {
        // Preserve the single strip where possible. For longer custom lists,
        // try wrapping across the work area and beside the selected text
        // before falling back to the original narrow two-button layout.
        let available = |left: i32, right: i32| {
            (((i64::from(right) - i64::from(left)) * 96 / i64::from(self.dpi)) - 25)
                .clamp(0, i64::from(i32::MAX)) as i32
        };
        let across = available(work.0, work.2);
        let side = available(work.0, selection.0).max(available(selection.2, work.2));
        [i32::MAX, across.min(880), across, side, 222]
            .into_iter()
            .find_map(|wrap_at| {
                let layout = Self { wrap_at, ..self };
                layout.position(work, selection).map(|area| (layout, area))
            })
    }

    pub fn position(self, work: Area, selection: Area) -> Option<Area> {
        // Use signed, widened coordinates until every edge fits the work area.
        let (w, h, gap) = (
            i64::from(self.width()),
            i64::from(self.height()),
            i64::from(self.px(8)),
        );
        let margin = if self.anchor.is_some() { 0 } else { gap };
        let left = i64::from(work.0) + margin;
        let right = i64::from(work.2) - w - margin;
        let top = i64::from(work.1);
        let bottom = i64::from(work.3) - h;
        if right < left || bottom < top || selection.0 >= selection.2 || selection.1 >= selection.3
        {
            return None;
        }
        if let Some(anchor) = self.anchor {
            // UIA provides the actual last line. A multi-line union can end
            // far past the text, especially on a short final line.
            let mut x = i64::from(anchor.end_right);
            let mut y = i64::from(anchor.end_bottom) + i64::from(self.px(4));
            if anchor.end_bottom > anchor.start_bottom {
                x -= w;
            } else if anchor.end_bottom < anchor.start_bottom {
                y -= h;
            }
            let (x, y) = (x.clamp(left, right), y.clamp(top, bottom));
            return Some(Area(x as i32, y as i32, (x + w) as i32, (y + h) as i32));
        }
        let [l, t, r, b] = [selection.0, selection.1, selection.2, selection.3].map(i64::from);
        let x = (l + (r - l) / 2 - w / 2).clamp(left, right);
        let y = (t + (b - t) / 2 - h / 2).clamp(top, bottom);
        // Clamp only across the direction of placement. Clamping a failed
        // candidate towards the selection would cover the text.
        [
            (x, t - gap - h),
            (x, b + gap),
            (r + gap, y),
            (l - gap - w, y),
        ]
        .into_iter()
        .find(|(x, y)| (left..=right).contains(x) && (top..=bottom).contains(y))
        .map(|(x, y)| Area(x as i32, y as i32, (x + w) as i32, (y + h) as i32))
    }

    pub fn hit(self, x: i32, y: i32) -> Option<Action> {
        let hit = |(action, Area(l, t, r, b))| {
            ((l..r).contains(&x) && (t..b).contains(&y)).then_some(action)
        };
        self.buttons()
            .map(|(a, r, _)| (a, r))
            .find_map(hit)
            .or_else(|| self.conversions().map(|(a, r, _)| (a, r)).find_map(hit))
    }

    pub fn buttons(self) -> impl Iterator<Item = (Action, Area, &'static str)> {
        let settings = ToolbarSettings::decode(self.options as u32).unwrap_or_else(|| {
            ToolbarSettings::from_legacy(self.options & 1 != 0, self.options & 2 != 0, 0)
        });
        let custom = CUSTOM
            .get()
            .filter(|_| self.connected)
            .map_or(&[][..], Vec::as_slice);
        let mut x = Self::INSET;
        let mut y = Self::INSET;
        let mut previous = None;
        // Gaps refer to all eight built-in positions, including hidden ones.
        (0..=settings.order.len())
            .flat_map(move |gap| {
                let before = custom
                    .iter()
                    .filter(move |(_, _, index)| *index == gap)
                    .map(|(tool, label, _)| {
                        let label = if matches!(tool, Tool::ImageTranslate | Tool::Todo) {
                            platform_win::locale::tool_label(tool.label())
                        } else {
                            label.as_str()
                        };
                        (*tool, label)
                    });
                let builtin = settings
                    .order
                    .get(gap)
                    .copied()
                    .filter(|tool| {
                        if self.connected {
                            // A single misrecognized character can change the destination.
                            settings.enabled(*tool)
                                && !(self.preview_lines > 0 && *tool == Tool::Open)
                        } else {
                            matches!(tool, Tool::Copy | Tool::SingleLine)
                        }
                    })
                    .map(|tool| (tool, platform_win::locale::tool_label(tool.label())));
                before.chain(builtin)
            })
            .map(move |(tool, label)| {
                let action = match tool {
                    Tool::Copy => Action::Copy,
                    Tool::Search => Action::Search,
                    Tool::Translate => Action::Translate,
                    Tool::ImageTranslate => Action::ImageTranslate,
                    Tool::Explain => Action::Explain,
                    Tool::Open => Action::Open,
                    Tool::SingleLine => Action::SingleLine,
                    Tool::Lookup => Action::Lookup,
                    Tool::Collect => Action::Collect,
                    Tool::Todo => Action::Todo,
                    _ => Action::Custom(tool),
                };
                // Fit the 13 dip font without forcing English actions onto
                // another row. Custom labels keep their original sizing.
                let (advance, max_width) =
                    if label.is_ascii() && !matches!(action, Action::Custom(_)) {
                        (8, 158)
                    } else {
                        (14, 126)
                    };
                let width = (46 + label.chars().count() as i32 * advance).clamp(70, max_width);
                if let Some(before) = previous {
                    x += if action.separate_from(before) { 11 } else { 2 };
                    if x + width > self.wrap_at {
                        x = Self::INSET;
                        y += self.button_height + 4;
                    }
                }
                previous = Some(action);
                let area = Area(
                    self.px(x),
                    self.px(y),
                    self.px(x + width),
                    self.px(y + self.button_height),
                );
                x += width;
                (action, area, label)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversion_hits_keep_regular_buttons_and_ocr_preview_separate() {
        for dpi in [96, 120, 144, 192, 288] {
            let work = Area(-3200, -80, 0, 1600);
            let source = Area(-1700, 700, -1500, 750);
            let (base, _) = Layout::new(dpi, true)
                .with_preview(1, 220)
                .fit(work, source)
                .unwrap();
            let values = units::choices("5 MiB").unwrap();
            let (layout, area) = base
                .with_conversions(work, source, values, base.px(122))
                .unwrap();
            assert!(work.contains(area) && !crate::intersects(area, source));
            assert_eq!(
                base.buttons().collect::<Vec<_>>(),
                layout.buttons().collect::<Vec<_>>()
            );
            assert_eq!(layout.conversions().count(), 2);
            for (action, rect, label) in layout.conversions() {
                assert_eq!(layout.hit(rect.0, rect.1), Some(action));
                assert_eq!(layout.hit(rect.2 - 1, rect.3 - 1), Some(action));
                assert_eq!(layout.hit(rect.2, rect.1), None);
                assert!(
                    layout
                        .hit(rect.0, layout.height() - layout.preview_height())
                        .is_none()
                );
                assert!(!action.uses_panel() && action.answer().is_none());
                assert_eq!(action.text("5 MiB"), Some(label.text()));
                assert!(action.text("5 Mb").is_none());
            }
        }
        assert!(Action::Convert(2).text("2 GB").is_none());
    }

    #[test]
    fn conversions_never_force_an_offscreen_or_disabled_copy_action() {
        let values = units::choices("5 MiB").unwrap();
        let small = Area(0, 0, 255, 200);
        let source = Area(10, 100, 60, 120);
        let (layout, _) = Layout::new(96, false).fit(small, source).unwrap();
        assert!(
            layout
                .with_conversions(small, source, values, 144)
                .is_none()
        );
        assert_eq!(layout.conversions().count(), 0);
        let mut settings = ToolbarSettings::default();
        settings.toggle(Tool::Copy);
        let disabled = Layout::new(96, true).with_options(settings.encode() as usize);
        assert!(
            disabled
                .with_conversions(Area(0, 0, 1920, 1080), source, values, 90)
                .is_none()
        );
    }

    #[test]
    fn keyboard_a_side_placement_and_compact_buttons_stay_clear_at_200_percent() {
        let layout = Layout::new(192, true);
        let work = Area(-1920, -500, 0, 1000);
        let left = Area(-1900, -495, -1700, 995);
        let right = Area(-240, -495, -20, 995);
        let a = layout.position(work, left).unwrap();
        let b = layout.position(work, right).unwrap();
        assert!(work.contains(a) && a.0 == left.2 + layout.px(8));
        assert!(work.contains(b) && b.2 == right.0 - layout.px(8));

        let narrow = Area(-520, -120, 0, 1080);
        let top = Area(-120, -115, -8, -65);
        assert!(layout.position(narrow, top).is_none());
        let (compact, bar) = layout.fit(narrow, top).unwrap();
        assert!(narrow.contains(bar) && bar.1 == top.3 + layout.px(8));
        let size = platform_win::locale::pick((324, 168), (468, 168), (324, 168));
        assert_eq!((bar.2 - bar.0, bar.3 - bar.1), size);
        let client = Area(0, 0, compact.width(), compact.height());
        assert_eq!(
            compact
                .buttons()
                .map(|(action, ..)| action)
                .collect::<Vec<_>>(),
            [
                Action::Copy,
                Action::Search,
                Action::Translate,
                Action::Explain
            ]
        );
        for (action, rect, _) in compact.buttons() {
            assert!(client.contains(rect));
            assert_eq!(compact.hit(rect.0, rect.1), Some(action));
            assert_eq!(compact.hit(rect.2 - 1, rect.3 - 1), Some(action));
            assert_eq!(compact.hit(rect.2, rect.1), None);
            assert_eq!(compact.hit(rect.0, rect.3), None);
        }
        assert_eq!(compact.hit(compact.px(50), compact.px(42)), None);
        assert_eq!(
            compact.hit(compact.px(50), compact.px(44)),
            Some(Action::Translate)
        );
        assert!(layout.fit(narrow, narrow).is_none());
    }

    #[test]
    fn toolbar_guard_foreground_focus_and_clipboard_revision() {
        let t = Target {
            window: 1,
            pid: 2,
            thread: 3,
            focus: 4,
            sequence: 5,
            owner: 6,
        };
        assert!(t.accepts(Some(t)));
        assert!(!t.accepts(None));
        for changed in [
            Target { window: 8, ..t },
            Target { pid: 8, ..t },
            Target { thread: 8, ..t },
            Target { focus: 8, ..t },
            Target { sequence: 8, ..t },
            Target { owner: 8, ..t },
        ] {
            assert!(!t.accepts(Some(changed)));
        }
        let zero = Target { sequence: 0, ..t };
        assert!(!zero.accepts(Some(zero)));
    }
    #[test]
    fn toolbar_guard_text_limits_and_explicit_actions() {
        for invalid in [&[][..], &[0], &[0xd800], &[32, 10, 13], &[97; 4097]] {
            assert!(selected(invalid).is_none());
        }
        let source = " 甲 😀 \r\n \n乙\u{2028}  A  B ";
        let text = selected(&source.encode_utf16().collect::<Vec<_>>()).unwrap();
        assert_eq!(Action::Copy.text(&text).as_deref(), Some(source));
        assert_eq!(
            Action::SingleLine.text(&text).as_deref(),
            Some("甲 😀 乙 A  B")
        );
        assert_eq!(Action::Close.text(&text), None);
    }
    #[test]
    fn toolbar_guard_all_lines_on_secondary_and_scaled_hit_zones() {
        let screen = Area(-1440, -300, 0, 2260);
        let work = Area(-1440, -300, 0, 2200);
        let layout = Layout::new(120, false);
        assert!(screen.selection(&[]).is_none());
        assert!(
            screen
                .selection(&[[-20., 10., 12., 15.], [-11., 25., 12., 15.]])
                .is_none()
        );
        assert!(screen.selection(&[[f64::NAN, 0., 4., 2.]]).is_none());
        let top = screen
            .selection(&[[-1439., -299.5, 130., 24.], [-1438., -270., 100., 24.]])
            .unwrap();
        let bottom = Area(-36, 2160, -12, 2190);
        let a = layout.position(work, top).unwrap();
        let b = layout.position(work, bottom).unwrap();
        assert!(work.contains(a) && a.1 > top.3 && work.contains(b) && b.3 < bottom.1);
        assert_eq!(layout.position(work, screen), None);
        let buttons = layout.buttons().collect::<Vec<_>>();
        assert_eq!(buttons.len(), 2);
        let [(Action::Copy, copy, _), (Action::SingleLine, single, _)] = buttons.as_slice() else {
            panic!("unexpected standalone toolbar: {buttons:?}");
        };
        assert_eq!(copy.0, layout.px(6));
        assert_eq!(copy.1, layout.px(6));
        assert_eq!(copy.3, layout.px(40));
        assert!(copy.2 < single.0);
        assert_eq!(layout.hit(layout.px(70), layout.px(20)), Some(Action::Copy));
        assert_eq!(
            layout.hit(layout.px(168), layout.px(20)),
            Some(Action::SingleLine)
        );
        assert_eq!(layout.hit(copy.0 - 1, copy.1), None);
        assert_eq!(layout.hit(copy.2, copy.1), None);
        assert_eq!(layout.hit(single.0 - 1, single.1), None);
        assert_eq!(layout.hit(single.2, single.1), None);
    }
}

#[test]
fn image_translation_requires_review_without_copy_or_text_answer() {
    let action = Action::ImageTranslate;
    assert!(action.uses_panel());
    assert_eq!(action.answer(), None);
    assert_eq!(action.text("never forwarded"), None);
    assert_eq!(Action::Translate.answer(), Some(Tool::Translate));
}

#[test]
fn todo_never_falls_back_to_copy_or_model() {
    assert!(Action::Todo.uses_panel());
    assert_eq!(Action::Todo.answer(), None);
    assert_eq!(Action::Todo.text("private"), None);
    assert!(!Action::Todo.separate_from(Action::Collect));
    assert!(Action::Todo.separate_from(Action::Explain));
}
