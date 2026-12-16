pub(super) use platform_win::selection::Target;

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
    SingleLine,
    Lookup,
    Collect,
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
    pub fn uses_panel(self) -> bool {
        matches!(self, Self::Lookup | Self::Collect)
    }

    pub fn text(self, selection: &str) -> Option<String> {
        match self {
            Self::Copy => Some(selection.to_owned()),
            Self::SingleLine => Some(
                selection
                    .split(['\r', '\n', '\u{85}', '\u{2028}', '\u{2029}'])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            // Panel actions never fall through to a clipboard operation.
            Self::Lookup | Self::Collect | Self::Close => None,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Layout {
    dpi: i32,
    connected: bool,
    compact: bool,
}
impl Layout {
    pub const fn new(dpi: i32, connected: bool) -> Self {
        Self {
            dpi,
            connected,
            compact: false,
        }
    }

    pub fn px(self, dip: i32) -> i32 {
        (dip * self.dpi + 48) / 96
    }

    fn close_left(self) -> i32 {
        if self.compact {
            170
        } else if self.connected {
            308
        } else {
            246
        }
    }

    pub fn width(self) -> i32 {
        self.px(self.close_left() + 36)
    }

    pub fn height(self) -> i32 {
        self.px(if self.compact { 78 } else { 42 })
    }

    pub fn fit(self, work: Area, selection: Area) -> Option<(Self, Area)> {
        [
            self,
            Self {
                compact: true,
                ..self
            },
        ]
        .into_iter()
        .find_map(|layout| layout.position(work, selection).map(|area| (layout, area)))
    }

    pub fn position(self, work: Area, selection: Area) -> Option<Area> {
        // Use signed, widened coordinates until every edge fits the work area.
        let (w, h, gap) = (
            i64::from(self.width()),
            i64::from(self.height()),
            i64::from(self.px(8)),
        );
        let left = i64::from(work.0) + gap;
        let right = i64::from(work.2) - w - gap;
        let top = i64::from(work.1);
        let bottom = i64::from(work.3) - h;
        if right < left || bottom < top || selection.0 >= selection.2 || selection.1 >= selection.3
        {
            return None;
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
        self.buttons().find_map(|(action, Area(l, t, r, b), _)| {
            ((l..r).contains(&x) && (t..b).contains(&y)).then_some(action)
        })
    }

    fn button(self, action: Action) -> Area {
        let (left, top, right) = match (self.compact, action) {
            (_, Action::Close) => (self.close_left(), 5, self.close_left() + 31),
            (false, Action::Copy) => (86, 5, if self.connected { 126 } else { 144 }),
            (false, Action::SingleLine) if self.connected => (130, 5, 200),
            (false, Action::SingleLine) => (148, 5, 242),
            (false, Action::Lookup) => (204, 5, 260),
            (false, Action::Collect) => (264, 5, 304),
            (true, Action::Copy) => (86, 5, 166),
            (true, Action::SingleLine) => (5, 41, if self.connected { 83 } else { 201 }),
            (true, Action::Lookup) => (87, 41, 147),
            (true, Action::Collect) => (151, 41, 201),
        };
        Area(
            self.px(left),
            self.px(top),
            self.px(right),
            self.px(top + 32),
        )
    }

    pub fn buttons(self) -> impl Iterator<Item = (Action, Area, &'static str)> {
        [
            (Action::Copy, "复制"),
            (Action::SingleLine, "单行复制"),
            (Action::Lookup, "查历史"),
            (Action::Collect, "收录"),
            (Action::Close, "×"),
        ]
        .into_iter()
        .filter(move |(action, _)| self.connected || !action.uses_panel())
        .map(move |(action, text)| (action, self.button(action), text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let (compact, bar) = layout.fit(narrow, top).unwrap();
        assert!(narrow.contains(bar) && bar.1 == top.3 + layout.px(8));
        assert_eq!((bar.2 - bar.0, bar.3 - bar.1), (412, 156));
        let client = Area(0, 0, compact.width(), compact.height());
        assert_eq!(compact.buttons().count(), 5);
        for (action, rect, _) in compact.buttons() {
            assert!(client.contains(rect));
            assert_eq!(compact.hit(rect.0, rect.1), Some(action));
            assert_eq!(compact.hit(rect.2 - 1, rect.3 - 1), Some(action));
        }
        assert_eq!(compact.hit(compact.px(95), compact.px(39)), None);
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
        assert_eq!(
            layout.hit(layout.px(116), layout.px(20)),
            Some(Action::Copy)
        );
        assert_eq!(
            layout.hit(layout.px(168), layout.px(20)),
            Some(Action::SingleLine)
        );
        assert_eq!(layout.hit(layout.px(70), layout.px(20)), None);
    }
}
