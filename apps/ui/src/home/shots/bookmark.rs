//! A main-window bookmark owns no entities, file paths, pixel data or edit state.
use super::*;

#[derive(Clone)]
pub(in crate::home) struct Bookmark {
    directory: gallery::DirectoryId,
    query: String,
    source: Option<Source>,
    filter: Option<String>,
    position: Option<Position>,
}

#[derive(Clone)]
pub(super) struct Position {
    key: gallery::DocumentKey,
    offset: f32,
}

fn valid_offset(offset: f32, height: Option<f32>) -> f32 {
    if !offset.is_finite() || offset < 0. {
        return 0.;
    }
    let limit = height
        .filter(|h| h.is_finite() && *h > 0.)
        .unwrap_or(thumbnails::HEIGHT);
    offset.min((limit - 1.).max(0.))
}

#[derive(Debug, PartialEq)]
enum Landing {
    Waiting,
    Top,
    Row { loaded: usize, row: usize },
}

// Wait for OCR because it can insert matches ahead of an otherwise visible tile.
fn resolve(
    rows: &[usize],
    cols: usize,
    searching: bool,
    matches: impl Fn(usize) -> bool,
) -> Landing {
    if searching {
        return Landing::Waiting;
    }
    let Some(at) = rows.iter().position(|&i| matches(i)) else {
        return Landing::Top;
    };
    // Leave a page below the anchor so a page boundary can't push it off the top.
    let loaded = at.saturating_add(PAGE).div_ceil(PAGE).saturating_mul(PAGE);
    Landing::Row {
        loaded,
        row: at / cols.max(1),
    }
}

impl Gallery {
    pub(in crate::home) fn bookmark(&self, cx: &App) -> Option<Bookmark> {
        if let Some(mark) = &self.resume {
            // Left again before the background directory read finished.
            return Some(mark.clone());
        }
        let directory = self.directory.clone()?;
        let field = self.query.read(cx);
        let query = self.sync_query.as_deref().unwrap_or_else(|| {
            if field.composing() {
                &self.search
            } else {
                field.query()
            }
        });
        let position = self.position.clone().or_else(|| {
            let top = self.list.logical_scroll_top();
            let &index = self.shown().get(top.item_ix.checked_mul(self.cols)?)?;
            let height = self
                .list
                .bounds_for_item(top.item_ix)
                .map(|b| b.size.height.into());
            Some(Position {
                key: self.items.get(index)?.document_key(),
                offset: valid_offset(top.offset_in_item.into(), height),
            })
        });
        Some(Bookmark {
            directory,
            query: query.to_owned(),
            source: self.source,
            filter: self.filter.clone(),
            position,
        })
    }

    pub(super) fn restore_filters(&mut self, directory: Option<gallery::DirectoryId>) {
        if self.directory.is_some() && self.directory != directory {
            self.source = None;
            self.filter = None;
            self.search.clear();
            self.sync_query = Some(String::new());
            self.position = None;
            self.loaded = PAGE;
            self.selected.clear();
            self.tag = None;
            self.index = index::State::default();
            self.list.reset(0);
        }
        self.directory = directory;
        if let Some(mark) = self.resume.take()
            && self.directory.as_ref() == Some(&mark.directory)
        {
            self.source = mark.source;
            self.filter = mark.filter;
            self.search = mark.query.trim().to_lowercase();
            self.sync_query = Some(mark.query);
            self.position = mark.position;
        }
    }

    pub(super) fn resume_layout(&mut self, keep: bool) {
        let Some(position) = &self.position else {
            return self.layout(keep);
        };
        let landing = resolve(&self.rows, self.cols, self.index.searching, |i| {
            self.items
                .get(i)
                .is_some_and(|item| item.matches_key(&position.key))
        });
        let (loaded, row, offset) = match landing {
            Landing::Waiting => return self.layout(keep),
            Landing::Top => (PAGE, 0, 0.),
            Landing::Row { loaded, row } => (loaded, row, position.offset),
        };
        self.position = None;
        self.loaded = loaded;
        self.layout(false);
        if !self.shown().is_empty() {
            self.list.scroll_to(gpui::ListOffset {
                item_ix: row,
                offset_in_item: px(offset),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Landing::*;

    #[test]
    fn anchor_follows_insertions_filtered_rows_and_new_column_counts() {
        let mut rows: Vec<_> = (0..300).step_by(2).collect();
        assert_eq!(
            resolve(&rows, 3, false, |id| id == 158),
            Row {
                loaded: 120,
                row: 26
            }
        );
        rows.splice(0..0, [1001, 1003]);
        assert_eq!(
            resolve(&rows, 3, false, |id| id == 158),
            Row {
                loaded: 160,
                row: 27
            }
        );
        assert_eq!(
            resolve(&rows, 2, false, |id| id == 158),
            Row {
                loaded: 160,
                row: 40
            }
        );
    }

    #[test]
    fn wait_for_ocr_before_returning_to_item_or_top() {
        let rows = [5, 9, 11];
        assert_eq!(
            resolve(&rows, 2, true, |_| panic!("still partial")),
            Waiting
        );
        assert_eq!(resolve(&rows, 2, false, |id| id == 7), Top);
        assert_eq!(resolve(&[], 0, false, |_| true), Top);
        assert_eq!(
            resolve(&rows, 2, false, |id| id == 5),
            Row {
                loaded: PAGE,
                row: 0
            }
        );
    }

    #[test]
    fn offset_stays_finite_and_inside_the_visible_row() {
        for bad in [f32::NAN, f32::INFINITY, -1.] {
            assert_eq!(valid_offset(bad, Some(256.)), 0.);
        }
        assert_eq!(valid_offset(17.5, Some(220.)), 17.5);
        assert_eq!(valid_offset(300., Some(240.)), 239.);
        assert_eq!(valid_offset(300., None), thumbnails::HEIGHT - 1.);
    }
}
