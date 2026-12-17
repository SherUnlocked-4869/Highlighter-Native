use crate::preferences;

// A single DWORD lets the host and all GPUI children read one coherent
// preference snapshot. Bits 0..6 carry integer hundredths, 7/8 the switches.
pub(crate) const KEY: &str = "LocalOcrV1";

#[derive(Clone, Copy, PartialEq)]
pub struct Options {
    pub detect_angle: bool,
    pub hot_start: bool,
    pub min_confidence: f32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            detect_angle: false,
            hot_start: true,
            min_confidence: 0.30,
        }
    }
}

impl Options {
    pub(crate) fn valid(value: u32) -> bool {
        value <= 0x1ff && value & 0x7f <= 100
    }

    pub fn load() -> Self {
        let Some(value) = preferences::get(KEY).filter(|n| Self::valid(*n)) else {
            return Self::default();
        };
        Self {
            detect_angle: value & 0x80 != 0,
            hot_start: value & 0x100 != 0,
            min_confidence: (value & 0x7f) as f32 / 100.,
        }
    }

    pub(super) fn percent(self) -> u8 {
        (self.min_confidence * 100.).round() as u8
    }

    // Only these two fields change the response for the same pixels.
    pub fn recognition_key(self) -> [u8; 2] {
        [u8::from(self.detect_angle), self.percent()]
    }

    pub fn save(self) -> bool {
        if !(0.0..=1.0).contains(&self.min_confidence) {
            return false;
        }
        let value = u32::from(self.percent())
            | (u32::from(self.detect_angle) << 7)
            | (u32::from(self.hot_start) << 8);
        preferences::set(KEY, value)
    }
}
