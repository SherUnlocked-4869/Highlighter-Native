//! Review-only findings. Ignoring one never edits or retries a paragraph.
use super::{Row, row_index};
use highlighter_host::comparison::audit::Audit;
use platform_win::{locale::pick, tr_format};
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Checks {
    ignored: HashSet<usize>,
    pressed: Option<usize>,
}

fn result(row: &Row) -> Option<&Audit> {
    if row.busy || row.skipped || row.missing() {
        None
    } else {
        row.audit.as_ref()
    }
}

impl Checks {
    pub fn flagged(&self, row: &Row) -> bool {
        !self.ignored.contains(&row.id) && result(row).is_some_and(Audit::differs)
    }

    pub fn ignore(&mut self, row: &Row) {
        if self.flagged(row) {
            self.ignored.insert(row.id);
        }
    }

    // A reply can replace a finding between pointer down and up, even
    // when the paragraph ID, button bounds and count remain unchanged.
    pub fn press(&mut self, id: usize) {
        self.pressed = Some(id);
    }

    pub fn release(&mut self, id: usize) -> bool {
        self.pressed.take() == Some(id)
    }

    pub fn changed(&mut self, id: usize) {
        if self.pressed == Some(id) {
            self.pressed = None;
        }
        self.ignored.remove(&id);
    }

    pub fn refresh(&mut self, previous: &[Row], current: &[Row]) {
        let same_finding = |&id: &usize| {
            let Some(before) = previous.iter().find(|r| r.id == id) else {
                return false;
            };
            let Some(after) = current.iter().find(|r| r.id == id) else {
                return false;
            };
            result(after).is_some()
                && result(before) == result(after)
                && before.source == after.source
                && before.translation == after.translation
                && before.edited == after.edited
        };
        self.pressed = self.pressed.filter(same_finding);
        self.ignored.retain(same_finding);
    }

    pub fn next(&self, items: &[Row], active: usize) -> Option<usize> {
        let start = row_index(items, active).map_or(0, |i| i + 1);
        items[start..]
            .iter()
            .chain(&items[..start])
            .find(|row| self.flagged(row))
            .map(|row| row.id)
    }

    pub fn hint(&self, row: &Row) -> Option<String> {
        let Some(audit) = result(row) else {
            return Some(
                pick(
                    "数字与变量未核对",
                    "Numbers and variables unchecked",
                    "數字與變數未核對",
                )
                .into(),
            );
        };
        if !self.flagged(row) {
            return None;
        }
        let mut parts = vec![
            if audit.corrected {
                pick(
                    "请复核 · 校对稿",
                    "Review · corrected input",
                    "請複核 · 校對稿",
                )
            } else {
                pick(
                    "请复核 · 识别文字",
                    "Review · OCR input",
                    "請複核 · 辨識文字",
                )
            }
            .to_owned(),
        ];
        for (list, missing) in [(&audit.missing, true), (&audit.extra, false)] {
            if !list.is_empty() {
                let tokens = list
                    .iter()
                    .map(|(key, count)| format!("{key} ×{count}"))
                    .collect::<Vec<_>>()
                    .join("  ");
                parts.push(if missing {
                    tr_format!("译文缺少 {tokens}", "Missing {tokens}", "譯文缺少 {tokens}")
                } else {
                    tr_format!("译文多出 {tokens}", "Extra {tokens}", "譯文多出 {tokens}")
                });
            }
        }
        if audit.more {
            parts.push(pick("另有差异", "More differences", "另有差異").to_owned());
        }
        Some(parts.join(" · "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::tests::sample;

    fn issue(id: usize) -> Row {
        let mut row = sample(id, "150", "150");
        row.audit = Some(Audit {
            corrected: true,
            missing: vec![("15".to_owned(), 2)],
            extra: vec![("150".to_owned(), 1)],
            more: false,
        });
        row
    }

    #[test]
    fn ignore_press_tracks_the_finding_through_batch_and_individual_replies() {
        let old = [issue(14), issue(3)];
        let mut current = [issue(3), issue(14)];
        let mut checks = Checks::default();
        checks.press(14);
        checks.changed(3);
        checks.refresh(&old, &current);
        assert!(checks.release(14));
        assert!(!checks.release(14));
        checks.press(14);
        checks.changed(14);
        assert!(!checks.release(14));
        checks.press(14);
        current[1].translation.push('!');
        checks.refresh(&old, &current);
        assert!(!checks.release(14));
        checks.press(14);
        checks.refresh(&old, &current[..1]);
        assert!(!checks.release(14));
    }

    #[test]
    fn next_and_ignore_follow_the_current_checked_version_only() {
        let mut rows = [issue(14), issue(9), issue(17), issue(2), issue(3)];
        rows[1].busy = true;
        rows[2].skipped = true;
        rows[3].translation.clear();
        let mut checks = Checks::default();
        assert_eq!(checks.next(&rows, 14), Some(3));
        assert!(checks.hint(&rows[0]).unwrap().contains("15 ×2"));
        checks.ignore(&rows[4]);
        assert_eq!(checks.next(&rows, 14), Some(14));
        assert!(checks.hint(&rows[4]).is_none());
        checks.ignore(&rows[0]);
        assert!(checks.next(&rows, 3).is_none());
        let mut changed = [issue(3), issue(14)];
        changed[0].translation = "150…".into();
        checks.refresh(&rows, &changed);
        assert_eq!(checks.next(&changed, 3), Some(3));
        checks.changed(14);
        assert_eq!(checks.next(&changed, 3), Some(14));
    }
}
