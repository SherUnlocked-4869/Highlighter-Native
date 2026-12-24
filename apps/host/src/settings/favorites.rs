//! Stable command IDs, independent of translated labels, tab order and hotkeys.
use crate::{home::*, preferences};

pub(super) const KEY: &str = "HomeFavoritesV1";
pub const LIMIT: usize = 6;
pub(super) const MAX_BYTES: usize = 2 + LIMIT;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Favorites {
    pub startup: bool,
    ids: Vec<usize>,
}

impl Default for Favorites {
    fn default() -> Self {
        Self {
            startup: false,
            ids: vec![
                CAPTURE,
                REGION_COPY,
                REGION_PIN,
                REGION_OCR,
                REGION_FAST,
                OPEN_PICTURES,
            ],
        }
    }
}

impl Favorites {
    pub fn ids(&self) -> &[usize] {
        &self.ids
    }

    fn allowed(id: usize) -> bool {
        id != SELECTION_KEY && KEY_COMMANDS.contains(&id) && u8::try_from(id).is_ok()
    }

    pub fn toggle(&mut self, id: usize) -> bool {
        if let Some(i) = self.ids.iter().position(|&v| v == id) {
            self.ids.remove(i);
        } else if self.ids.len() < LIMIT && Self::allowed(id) {
            self.ids.push(id);
        } else {
            return false;
        }
        true
    }

    pub(super) fn decode(bytes: &[u8]) -> Option<Self> {
        let [1, startup @ 0..=1, ids @ ..] = bytes else {
            return None;
        };
        if ids.len() > LIMIT {
            return None;
        }
        let mut list = Self {
            startup: *startup == 1,
            ids: Vec::with_capacity(ids.len()),
        };
        for &value in ids {
            let id = usize::from(value);
            if Self::allowed(id) && !list.ids.contains(&id) {
                list.ids.push(id);
            }
        }
        (!list.ids.is_empty()).then_some(list)
    }

    fn encode(&self) -> Option<Vec<u8>> {
        let mut bytes = vec![1, self.startup as u8];
        bytes.extend(self.ids.iter().map(|&id| id as u8));
        (Self::decode(&bytes).as_ref() == Some(self)).then_some(bytes)
    }

    pub fn load() -> Self {
        preferences::binary(KEY, MAX_BYTES)
            .ok()
            .flatten()
            .and_then(|v| Self::decode(&v))
            .unwrap_or_default()
    }

    pub fn save(&self) -> bool {
        self.encode()
            .is_some_and(|bytes| preferences::set_binary(KEY, &bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_installs_stay_on_capture_and_defaults_have_no_navigation_duplicates() {
        let list = Favorites::default();
        assert!(!list.startup);
        assert_eq!(list.ids.len(), LIMIT);
        for id in [CLIPBOARD, OPEN_GALLERY, LOCAL_SEARCH, SELECTION_KEY] {
            assert!(!list.ids.contains(&id));
        }
        assert_eq!(Favorites::decode(&list.encode().unwrap()), Some(list));
        assert!(KEY_COMMANDS.into_iter().all(|id| id <= u8::MAX as usize));
    }

    #[test]
    fn ordering_limits_and_cancellation_preserve_committed_selection() {
        let saved = Favorites::default();
        let mut draft = saved.clone();
        assert!(!draft.toggle(LOCAL_SEARCH));
        for &id in saved.ids() {
            assert!(draft.toggle(id));
        }
        assert!(draft.encode().is_none());
        assert!(!draft.toggle(SELECTION_KEY));
        assert!(draft.toggle(LOCAL_SEARCH));
        draft.startup = true;
        assert_eq!(
            Favorites::decode(&draft.encode().unwrap()),
            Some(draft.clone())
        );
        assert!(draft.toggle(REGION_QR));
        assert!(draft.toggle(LOCAL_SEARCH));
        assert!(draft.toggle(LOCAL_SEARCH));
        assert_eq!(draft.ids(), &[REGION_QR, LOCAL_SEARCH]);
        drop(draft);
        assert_eq!(saved, Favorites::default());
    }

    #[test]
    fn unknown_removed_or_repeated_commands_cannot_create_new_actions() {
        let ids = [
            1,
            1,
            250,
            CAPTURE as u8,
            CAPTURE as u8,
            SELECTION_KEY as u8,
            REGION_COPY as u8,
        ];
        assert_eq!(
            Favorites::decode(&ids).unwrap().ids(),
            &[CAPTURE, REGION_COPY]
        );
        for invalid in [
            &[][..],
            &[1, 1],
            &[2, 1, 4],
            &[1, 2, 4],
            &[1, 1, 251],
            &[1, 0, 4, 9, 10, 11, 12, 13, 18],
        ] {
            assert!(Favorites::decode(invalid).is_none());
        }
    }
}
