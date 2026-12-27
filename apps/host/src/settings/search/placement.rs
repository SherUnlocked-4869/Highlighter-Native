//! Local window geometry has a different lifetime from search options. Keep
//! display-specific offsets out of portable backups and settings-page writes.
use super::{Deserialize, Serialize, preferences};

const LIMIT: usize = 4096;
const SCREENS: usize = 16;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PanelPlacement {
    size: Option<(u16, u16)>,
    // Logical pixels relative to each work area. Keep fractional offsets so
    // reopening at e.g. 150% can recover the exact physical pixel.
    offsets: Vec<(String, (f64, f64))>,
    #[serde(skip)]
    dirty: bool,
}

impl PanelPlacement {
    pub(crate) const KEY: &str = "LocalSearchPlacementV1";
    pub const MIN: (u16, u16) = (620, 420);
    pub const DEFAULT: (u16, u16) = (840, 620);

    pub fn load() -> Self {
        preferences::binary(Self::KEY, LIMIT)
            .ok()
            .flatten()
            .and_then(|data| Self::decode(&data))
            .unwrap_or_default()
    }

    fn decode(data: &[u8]) -> Option<Self> {
        let value: Self = serde_json::from_slice(data).ok()?;
        (value.size.is_none_or(Self::valid_size)
            && value.offsets.len() <= SCREENS
            && value.offsets.iter().all(|(id, (x, y))| {
                !id.is_empty()
                    && id.len() <= 64
                    && (0.0..=65535.0).contains(x)
                    && (0.0..=65535.0).contains(y)
            }))
        .then_some(value)
    }

    pub fn flush(&mut self) {
        self.flush_with(|bytes| preferences::set_binary(Self::KEY, bytes));
    }

    // Keep the warm window usable after a failed write and retry on dismissal.
    fn flush_with(&mut self, write: impl FnOnce(&[u8]) -> bool) {
        if self.dirty
            && let Ok(bytes) = serde_json::to_vec(self)
            && bytes.len() <= LIMIT
            && write(&bytes)
        {
            self.dirty = false;
        }
    }

    fn valid_size((w, h): (u16, u16)) -> bool {
        (Self::MIN.0..=16384).contains(&w) && (Self::MIN.1..=16384).contains(&h)
    }

    pub fn size(&self) -> (u16, u16) {
        self.size.unwrap_or(Self::DEFAULT)
    }

    pub fn set_size(&mut self, size: (u16, u16)) -> bool {
        if !Self::valid_size(size) || self.size() == size {
            return false;
        }
        self.size = Some(size);
        self.dirty = true;
        true
    }

    pub fn offset(&self, display: &str) -> Option<(f64, f64)> {
        self.offsets
            .iter()
            .find(|(id, _)| id == display)
            .map(|(_, xy)| *xy)
    }

    pub fn set_offset(&mut self, display: &str, xy: (f64, f64)) {
        if display.is_empty() || self.offset(display) == Some(xy) {
            return;
        }
        self.offsets.retain(|(id, _)| id != display);
        self.offsets.insert(0, (display.to_owned(), xy));
        self.offsets.truncate(SCREENS);
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_placement_recovers_size_and_last_offset_per_screen() {
        let mut panel = PanelPlacement::default();
        assert!(panel.set_size((900, 540)));
        panel.set_offset("A", (30., 20.));
        panel.set_offset("B", (40., 50.));
        panel.set_offset("A", (101. / 1.5, 7.5));
        let mut bytes = Vec::new();
        panel.flush_with(|data| {
            bytes.extend_from_slice(data);
            true
        });
        let loaded = PanelPlacement::decode(&bytes).unwrap();
        assert_eq!(loaded, panel);
        assert_eq!(loaded.offset("A"), Some((101. / 1.5, 7.5)));
        assert_eq!(loaded.offset("B"), Some((40., 50.)));
        assert_eq!(loaded.offset("C"), None);
    }

    #[test]
    fn retry_a_failed_write_only_until_the_latest_placement_is_saved() {
        let mut panel = PanelPlacement::default();
        panel.set_offset("A", (21., 42.));
        panel.flush_with(|_| false);
        assert_eq!(panel.offset("A"), Some((21., 42.)));
        assert!(panel.dirty);
        panel.flush_with(|_| true);
        assert!(!panel.dirty);
        panel.flush_with(|_| panic!("unchanged window should not write"));
    }

    #[test]
    fn invalid_geometry_is_ignored_and_screen_history_is_bounded() {
        assert!(PanelPlacement::decode(b"broken").is_none());
        assert!(PanelPlacement::decode(br#"{"size":[0,5],"offsets":[]}"#).is_none());
        assert!(PanelPlacement::decode(br#"{"offsets":[["A",[-1,2]]]}"#).is_none());
        let mut panel = PanelPlacement::default();
        for i in 0..=SCREENS {
            panel.set_offset(&i.to_string(), (0., 0.));
        }
        assert_eq!(panel.offset("0"), None);
        assert_eq!(panel.offsets.len(), SCREENS);
    }
}
