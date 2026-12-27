//! Search proofs are transient. Keep one query, booleans and file identities,
//! never decrypted bodies, OCR text or a searchable copy of the library.
use super::*;
use crate::gallery::change::Watch;
use std::collections::HashMap;

#[derive(Clone, Copy)]
enum Outcome {
    Hit,
    Miss(u64, Identity),
    // A miss in known abbreviated input does not exclude longer searches.
    Limited,
    Unknown,
}

#[derive(Default)]
pub struct OcrSearch {
    query: String,
    entries: HashMap<u64, Outcome>,
    root: Option<Identity>,
    watch: Option<Watch>,
    #[cfg(test)]
    pub(in crate::surface::gallery) reads: usize,
}

impl OcrSearch {
    pub fn hits(&self) -> impl Iterator<Item = u64> + '_ {
        self.entries
            .iter()
            .filter_map(|(&id, state)| matches!(state, Outcome::Hit).then_some(id))
    }

    #[cfg(test)]
    pub(in crate::surface::gallery) fn lose_notifications(&mut self) {
        self.watch = None;
    }

    pub fn partial(&self) -> bool {
        self.entries.values().any(|v| matches!(v, Outcome::Unknown))
    }

    fn extends(&self, next: &str) -> bool {
        self.watch.is_some()
            && !self.query.is_empty()
            && next.len() > self.query.len()
            && next.starts_with(&self.query)
            && ignores_spaces(&self.query) == ignores_spaces(next)
            && !self.partial()
    }

    /// This estimate affects only the input delay. The worker rechecks every
    /// exclusion against real file identities even when no event was reported.
    pub fn delay_ms(previous: Option<&Self>, query: &str, items: &[Item]) -> u64 {
        let previous = previous.filter(|p| p.extends(query));
        let candidates = items
            .iter()
            .filter(|item| {
                matches!(item.ocr, Ocr::Done(_))
                    && !matches!(
                        previous.and_then(|p| p.entries.get(&item.ocr_token)),
                        Some(Outcome::Miss(..))
                    )
            })
            .take(33)
            .count();
        if candidates <= 32 { 32 } else { 160 }
    }

    fn unchanged(&mut self, root: Option<Identity>) -> bool {
        root.is_some()
            && self.root == root
            && self
                .watch
                .as_mut()
                .is_some_and(|watch| watch.drain().is_ok_and(|names| names.is_empty()))
    }

    fn excludes(&self, item: &Item, path: &Path) -> Option<Outcome> {
        let proof = *self.entries.get(&item.ocr_token)?;
        let Outcome::Miss(size, id) = proof else {
            return None;
        };
        if id.index == 0 || id.changed == 0 || item.file.index == 0 || item.file.changed == 0 {
            return None;
        }
        (stamp(path).ok()? == (item.bytes, item.file)
            && stamp(&path.with_extension("ocr")).ok()? == (size, id))
            .then_some(proof)
    }

    /// The input is an immutable snapshot of the visible gallery. A canceled
    /// pass must never become the starting point for a later edit.
    pub fn run(
        items: &[Item],
        query: String,
        previous: Option<Self>,
        cancel: &AtomicBool,
    ) -> Option<Self> {
        if cancel.load(Ordering::Acquire) {
            return None;
        }
        let mut result = Self {
            query,
            ..Self::default()
        };
        if result.query.is_empty() {
            return Some(result);
        }
        let folder = directory(false).ok();
        let root = folder
            .as_ref()
            .and_then(|dir| Identity::directory(&dir.path).ok());
        let mut prior = previous.filter(|p| p.extends(&result.query));
        let reusable = prior.as_mut().is_some_and(|p| p.unchanged(root));
        let watch = if reusable {
            prior.as_mut().and_then(|p| p.watch.take())
        } else {
            prior = None;
            folder
                .as_ref()
                .zip(root)
                .and_then(|(dir, id)| Watch::start(&dir.path, id).ok())
        };
        for item in items.iter().filter(|i| matches!(i.ocr, Ocr::Done(_))) {
            if cancel.load(Ordering::Acquire) {
                return None;
            }
            let outcome = if folder.as_ref() == Some(item.folder.as_ref()) {
                let path = item.folder.path.join(&item.id).with_extension("png");
                prior
                    .as_ref()
                    .and_then(|p| p.excludes(item, &path))
                    .unwrap_or_else(|| {
                        #[cfg(test)]
                        {
                            result.reads += 1;
                        }
                        match item.check_text(&path, &result.query) {
                            Some((true, _)) => Outcome::Hit,
                            Some((false, _))
                                if item
                                    .ocr_scope
                                    .is_some_and(|scope| scope.scaled() || scope.truncated) =>
                            {
                                Outcome::Limited
                            }
                            Some((false, (size, id))) => Outcome::Miss(size, id),
                            None => Outcome::Unknown,
                        }
                    })
            } else {
                Outcome::Unknown
            };
            result.entries.insert(item.ocr_token, outcome);
        }
        if cancel.load(Ordering::Acquire) {
            return None;
        }
        let current = directory(false).ok();
        let end = current
            .as_ref()
            .and_then(|dir| Identity::directory(&dir.path).ok());
        if current != folder
            || root.map(|r| (r.volume, r.index)) != end.map(|r| (r.volume, r.index))
        {
            result
                .entries
                .values_mut()
                .for_each(|v| *v = Outcome::Unknown);
            return Some(result);
        }
        result.root = root;
        result.watch = watch;
        let interrupted = result.watch.is_some() && !result.unchanged(end);
        if interrupted || result.partial() {
            // A change during the scan might have invalidated an earlier
            // exclusion. Retry without exclusions once and keep it untrusted.
            result.watch = None;
            if reusable {
                let mut retry = Self::run(items, result.query, None, cancel)?;
                retry.watch = None;
                return Some(retry);
            }
            if interrupted {
                // An untracked change during a full pass also makes the
                // result uncertain. Never present a definite empty state.
                result
                    .entries
                    .values_mut()
                    .for_each(|v| *v = Outcome::Unknown);
            }
        }
        Some(result)
    }
}
