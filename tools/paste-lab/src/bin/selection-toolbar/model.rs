#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Target {
    pub window: usize,
    pub pid: u32,
    pub thread: u32,
    pub focus: usize,
    pub sequence: u32,
    pub owner: usize,
}

impl Target {
    pub fn accepts(self, current: Option<Self>) -> bool {
        self.sequence != 0 && current == Some(self)
    }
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
    SingleLine,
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
            Self::Close => None,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Layout(pub i32);
impl Layout {
    pub fn px(self, dip: i32) -> i32 {
        (dip * self.0 + 48) / 96
    }

    pub fn position(self, work: Area, selection: Area) -> Option<Area> {
        let (w, h, gap) = (self.px(282), self.px(42), self.px(8));
        let left = work.0 + gap;
        let right = work.2 - w - gap;
        if right < left {
            return None;
        }
        let x = (selection.0 + (selection.2 - selection.0) / 2 - w / 2).clamp(left, right);
        [selection.1 - gap - h, selection.3 + gap]
            .into_iter()
            .map(|y| Area(x, y, x + w, y + h))
            .find(|a| work.contains(*a))
    }

    pub fn hit(self, x: i32, y: i32) -> Option<Action> {
        if !(self.px(5)..self.px(37)).contains(&y) {
            return None;
        }
        self.buttons()
            .into_iter()
            .find_map(|(action, left, right, _)| (left..right).contains(&x).then_some(action))
    }
    pub fn buttons(self) -> [(Action, i32, i32, &'static str); 3] {
        [
            (Action::Copy, self.px(86), self.px(144), "复制"),
            (Action::SingleLine, self.px(148), self.px(242), "单行复制"),
            (Action::Close, self.px(246), self.px(277), "×"),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        let layout = Layout(120);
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
