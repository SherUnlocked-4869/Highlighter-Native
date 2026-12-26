//! Appearance belongs to the native widget, not to a task, its undo history
//! or a restored library. One value keeps the two settings consistent.
use crate::preferences;
const KEY: &str = "TodoWidgetAppearance";
const TUCK: u32 = 0x100;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WidgetOptions {
    pub transparency: u8,
    pub tuck: bool,
}

impl WidgetOptions {
    pub const STEPS: [u8; 5] = [0, 15, 30, 45, 60];

    fn decode(value: u32) -> Self {
        let transparency = (value & 255) as u8;
        if value & !(TUCK | 255) != 0 || !Self::STEPS.contains(&transparency) {
            return Self::default();
        }
        Self {
            transparency,
            tuck: value & TUCK != 0,
        }
    }

    fn encode(self) -> u32 {
        u32::from(self.transparency) | if self.tuck { TUCK } else { 0 }
    }

    pub fn load() -> Self {
        Self::decode(preferences::get(KEY).unwrap_or(0))
    }

    pub fn save(self) -> bool {
        Self::STEPS.contains(&self.transparency) && preferences::set(KEY, self.encode())
    }
}

#[test]
fn invalid_or_future_widget_values_never_hide_the_window() {
    for transparency in WidgetOptions::STEPS {
        for tuck in [true, false] {
            let v = WidgetOptions { transparency, tuck };
            assert_eq!(WidgetOptions::decode(v.encode()), v);
        }
    }
    for bad in [100, 0xffff_ffff, 0x200, 255, TUCK + 61] {
        assert_eq!(WidgetOptions::decode(bad), WidgetOptions::default());
    }
}
