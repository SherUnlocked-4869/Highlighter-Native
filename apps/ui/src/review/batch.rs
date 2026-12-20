//! Paragraph checkboxes are independent of the text selection. Keep OCR IDs,
//! never list indices, since retries may insert or reorder paragraphs.
use super::*;
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Batch {
    checked: HashSet<usize>,
    // Close the interval between sending a command and the first busy row.
    // After that, the host keeps the remaining rows busy until the last batch.
    pub(super) pending: bool,
}

pub(super) fn visible(items: &[Row]) -> bool {
    items.iter().any(|r| r.skipped || r.missing())
}

impl Batch {
    pub(super) fn locked(&self, items: &[Row]) -> bool {
        self.pending || items.iter().any(|r| r.busy)
    }

    pub(super) fn contains(&self, id: usize) -> bool {
        self.checked.contains(&id)
    }

    pub(super) fn count(&self) -> usize {
        self.checked.len()
    }

    pub(super) fn clear(&mut self) -> bool {
        let had_checks = !self.checked.is_empty();
        self.checked.clear();
        had_checks
    }

    pub(super) fn toggle(&mut self, items: &[Row], id: usize) {
        if visible(items)
            && !self.locked(items)
            && row_index(items, id).is_some()
            && !self.checked.remove(&id)
        {
            self.checked.insert(id);
        }
    }

    pub(super) fn targets(&self, items: &[Row], skipped: bool) -> Vec<usize> {
        if self.locked(items) {
            return Vec::new();
        }
        items
            .iter()
            .filter(|r| r.skipped != skipped && self.contains(r.id))
            .map(|r| r.id)
            .collect()
    }

    pub(super) fn refresh(&mut self, items: &[Row], success: bool) {
        let acknowledged = std::mem::take(&mut self.pending);
        if self.checked.is_empty() {
            return;
        }
        if (acknowledged && success) || !visible(items) {
            self.clear();
        } else {
            self.checked = items
                .iter()
                .filter(|r| self.contains(r.id))
                .map(|r| r.id)
                .collect();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::tests::sample;

    #[test]
    fn successful_first_five_can_be_excluded_and_restored_with_a_later_failure() {
        let mut rows: Vec<_> = (0..5).map(|i| sample(50 - i, "source", "译文")).collect();
        let mut batch = Batch::default();
        assert!(!visible(&rows));
        rows.push(sample(9, "failed", ""));
        assert!(visible(&rows));
        assert!(batch.targets(&rows, true).is_empty());
        for id in [50, 49, 48, 47, 46] {
            batch.toggle(&rows, id);
        }
        assert_eq!(batch.targets(&rows, true), [50, 49, 48, 47, 46]);
        batch.pending = true;
        assert!(batch.targets(&rows, true).is_empty());
        for row in &mut rows[..5] {
            row.skipped = true;
        }
        rows[5].translation = "译文".into();
        batch.refresh(&rows, true);
        assert!(visible(&rows));
        assert_eq!(batch.count(), 0);
        batch.toggle(&rows, 50);
        batch.toggle(&rows, 9);
        assert_eq!(batch.targets(&rows, false), [50]);
        assert_eq!(batch.targets(&rows, true), [9]);
    }

    #[test]
    fn all_failed_selections_survive_reordering_and_rejections() {
        let mut rows = vec![sample(7, "A", ""), sample(1, "B", ""), sample(33, "C", "")];
        let mut batch = Batch::default();
        batch.toggle(&rows, 7);
        batch.toggle(&rows, 33);
        batch.pending = true;
        rows.reverse();
        batch.refresh(&rows, false);
        assert_eq!(batch.targets(&rows, true), [33, 7]);
        rows.pop();
        batch.refresh(&rows, true);
        assert_eq!(batch.count(), 1);
        assert_eq!(batch.targets(&rows, true), [33]);
        rows[1].busy = true;
        assert!(batch.locked(&rows));
        assert!(batch.targets(&rows, true).is_empty());
        for r in &mut rows {
            r.busy = false;
            r.translation = "译文".into();
        }
        batch.refresh(&rows, true);
        assert_eq!(batch.count(), 0);
        assert!(!visible(&rows));
    }
}
