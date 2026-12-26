//! Narrow the catalog before asking the archive for any text. A scope
//! contains source names and local day boundaries, never clipboard contents.
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
enum Period {
    #[default]
    All,
    Today,
    Week,
    Unknown,
}

impl Period {
    const ALL: [Self; 4] = [Self::All, Self::Today, Self::Week, Self::Unknown];
    fn caption(self) -> &'static str {
        match self {
            Self::All => "全部时间",
            Self::Today => "今天",
            Self::Week => "近 7 天",
            Self::Unknown => "时间未知",
        }
    }
    fn key(self) -> Option<String> {
        (self != Self::All).then(|| self.caption().to_owned())
    }
}

#[derive(Default, Clone, Debug, Eq, PartialEq)]
enum Source {
    #[default]
    All,
    Unknown,
    Application(Arc<str>),
}
impl Source {
    fn key(&self) -> Option<String> {
        match self {
            Self::All => None,
            Self::Unknown => Some(String::new()),
            Self::Application(name) => Some(name.to_string()),
        }
    }
    fn caption(&self) -> String {
        match self {
            Self::All => tr("全部来源").to_owned(),
            Self::Unknown => tr("未知来源").to_owned(),
            Self::Application(name) => name.to_string(),
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct Scope {
    source: Source,
    period: Period,
    days: Option<[u64; 2]>,
}

impl Scope {
    #[cfg(test)]
    pub(super) fn for_source(name: &str) -> Self {
        Self {
            source: if name.is_empty() {
                Source::Unknown
            } else {
                Source::Application(name.into())
            },
            ..Default::default()
        }
    }

    pub(super) fn active(&self) -> bool {
        self.by_source() || self.period != Period::All
    }
    pub(super) fn by_source(&self) -> bool {
        self.source != Source::All
    }
    pub(super) fn refresh(&mut self) -> bool {
        let previous = self.days;
        let count = match self.period {
            Period::Today => 1,
            Period::Week => 7,
            _ => {
                self.days = None;
                return previous.is_some();
            }
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        self.days = native::local_days(now, count);
        self.days != previous
    }
    pub(super) fn matches(&self, item: &Item) -> bool {
        let app = match &self.source {
            Source::All => true,
            Source::Unknown => item.source.is_none(),
            Source::Application(name) => item.source.as_ref() == Some(name),
        };
        app && match self.period {
            Period::All => true,
            Period::Unknown => item.recorded == 0,
            Period::Today | Period::Week => {
                item.recorded != 0
                    && self
                        .days
                        .is_some_and(|[lo, hi]| (lo..hi).contains(&item.recorded))
            }
        }
    }
}

impl Panel {
    pub(super) fn scope_bar(&self, search: Div, cx: &mut Context<Self>) -> Div {
        let enabled = self.search_ready(cx) && !self.publishing && self.pending_copy.is_none();
        let scope = &self.scope;
        let time = self.scope_picker.button(
            "clipboard-dates",
            tr("记录时间").into(),
            tr(scope.period.caption()).into(),
            locale::pick(102., 128., 102.),
            enabled,
            scope.period.key(),
            || {
                Period::ALL
                    .into_iter()
                    .map(|t| (t.key(), tr(t.caption()).to_owned()))
                    .collect()
            },
            |panel: &mut Self, key, w, cx| {
                if panel.search_ready(cx) {
                    panel.scope.period = Period::ALL
                        .into_iter()
                        .find(|t| t.key() == key)
                        .unwrap_or_default();
                    panel.rebuild(Change::Filter, cx);
                    w.focus(panel.nav.handle(Stop::History), cx);
                }
            },
            cx,
        );
        let source = self.scope_picker.button(
            "clipboard-sources",
            tr("来源").into(),
            scope.source.caption(),
            locale::pick(117., 143., 117.),
            enabled,
            scope.source.key(),
            || {
                let mut choices = vec![
                    (None, tr("全部来源").to_owned()),
                    (Some(String::new()), tr("未知来源").to_owned()),
                ];
                let mut names = self.history.sources();
                if let Source::Application(current) = &scope.source {
                    names.push(current.as_ref());
                }
                names.sort_unstable();
                names.dedup();
                choices.extend(
                    names
                        .into_iter()
                        .map(|name| (Some(name.to_owned()), name.to_owned())),
                );
                choices
            },
            |panel: &mut Self, key, w, cx| {
                if !panel.search_ready(cx) {
                    return;
                }
                panel.scope.source = match key {
                    None => Source::All,
                    Some(key) if key.is_empty() => Source::Unknown,
                    Some(key) if native::valid_source(&key) => Source::Application(key.into()),
                    _ => return,
                };
                panel.rebuild(Change::Filter, cx);
                w.focus(panel.nav.handle(Stop::History), cx);
            },
            cx,
        );
        let mark = |button: Stateful<Div>, active| {
            button.when(active, |d| {
                d.border_color(self.nav.palette.accent)
                    .bg(self.nav.palette.soft)
                    .text_color(self.nav.palette.on_soft)
            })
        };
        div()
            .mx(px(14.))
            .mt(px(6.))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(search.flex_1().min_w_0())
            .child(mark(time, scope.period != Period::All))
            .child(mark(source, scope.source != Source::All))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, source: Option<&str>, time: u64) -> Item {
        let mut row = Item::new(Content::Text(name.to_owned())).unwrap();
        row.source = source.map(Arc::from);
        row.recorded = time;
        row
    }

    #[test]
    fn calendar_uses_local_midnight_and_includes_today_once() {
        let now = 1_798_248_321;
        let [today, end] = native::local_days(now, 1).unwrap();
        let [start, week_end] = native::local_days(now, 7).unwrap();
        assert_eq!(end, week_end);
        assert!(start < today && today <= now && now < end);
        assert_eq!(native::local_days(end, 1).unwrap()[0], end);
        assert_eq!(native::local_days(start, 1).unwrap()[0], start);
        assert!(native::recorded_time(today).unwrap().ends_with("00:00"));
        let filter = Scope {
            period: Period::Week,
            days: Some([start, end]),
            source: Source::All,
        };
        for (time, ok) in [
            (0, false),
            (start - 1, false),
            (start, true),
            (end - 1, true),
            (end, false),
        ] {
            assert_eq!(filter.matches(&item("x", None, time)), ok);
        }
    }

    #[test]
    fn metadata_counts_and_category_include_only_eligible_rows() {
        let mut history = History::default();
        // Pinning applies the existing retention policy. Keep all dated fixtures recent.
        let base = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            - 200;
        let a = history
            .insert(item("alpha 1", Some("a.exe"), base + 150))
            .unwrap();
        let b = history
            .insert(item("alpha 2", Some("b.exe"), base + 110))
            .unwrap();
        history
            .insert(item(
                "https://example.invalid/alpha",
                Some("a.exe"),
                base + 110,
            ))
            .unwrap();
        history
            .insert(item("alpha 3", Some("a.exe"), base + 90))
            .unwrap();
        let absent = history.insert(item("alpha 4", None, 0)).unwrap();
        history.pin(a);
        assert_eq!(history.len(), 5);
        let mut filter = Scope {
            period: Period::Today,
            days: Some([base + 100, base + 200]),
            source: Source::Application("a.exe".into()),
        };
        let (ids, counts) = history.filter_in(&filter, "alpha", Category::Text, false, |_| false);
        assert_eq!(ids, [a]);
        assert_eq!(counts[Category::All as usize], 2);
        assert_eq!(counts[Category::Text as usize], 1);
        assert_eq!(counts[Category::Link as usize], 1);
        assert_eq!(
            history
                .filter_in(&filter, "alpha", Category::All, true, |_| false)
                .0,
            [a]
        );
        filter.source = Source::Application("b.exe".into());
        assert_eq!(
            history
                .filter_in(&filter, "alpha", Category::All, false, |_| false)
                .0,
            [b]
        );
        filter.source = Source::Unknown;
        filter.period = Period::Unknown;
        assert_eq!(
            history
                .filter_in(&filter, "", Category::All, false, |_| false)
                .0,
            [absent]
        );
        let before = history.len();
        assert!(
            history
                .insert_visible(
                    item("direct", Some("c.exe"), 120),
                    "",
                    Category::All,
                    false,
                    &filter
                )
                .is_err()
        );
        assert_eq!(history.len(), before);
    }

    #[test]
    fn cleanup_reviews_all_pages_but_never_other_tabs_sources_dates_or_pins() {
        let mut history = History::default();
        let mut keep = Vec::new();
        let day = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() - 300;
        let application = Some("sample.exe");
        for i in 0..163 {
            let id = history.insert(item(&format!("needle {i}"), application, day)).unwrap();
            if i % 50 == 0 {
                history.pin(id);
                keep.push(id);
            }
        }
        for extra in [
            item("https://example.invalid/needle", application, day),
            item("needle early", application, day - 1),
            item("needle late", application, day + 200),
            item("needle unknown", None, 0),
            item("needle other", Some("other.exe"), day),
            item("other", application, day),
        ] {
            keep.push(history.insert(extra).unwrap());
        }
        let scope = Scope {
            source: Source::Application("sample.exe".into()),
            period: Period::Today,
            days: Some([day, day + 200]),
        };
        let pins = history.removal_plan(&scope, "needle", Category::Text, true, |_| true);
        assert_eq!(pins.counts(), (4, 0, 4));
        assert!(!history.remove_reviewed(&pins, &scope, "needle", Category::Text, true, |_| true));
        let plan = history.removal_plan(&scope, "needle", Category::Text, false, |_| true);
        assert_eq!(plan.counts(), (163, 159, 4));
        assert!(!history.remove_reviewed(&plan, &scope, "needle", Category::All, false, |_| true));
        assert!(history.remove_reviewed(&plan, &scope, "needle", Category::Text, false, |_| true));
        assert_eq!(history.len(), keep.len());
        assert!(keep.iter().all(|&id| history.get(id).is_some()));
    }

    #[test]
    fn source_is_applied_before_reading_archive_and_after_duplicate_changes() {
        let mut sample = history::archive::samples::Samples::new(
            (0..501).map(|i| Content::Text(format!("entry {i} {}", "z".repeat(100)))),
            false,
        );
        for i in (1..=501).step_by(2) {
            sample.saved.recorded(i, Some("second.exe".into()), false);
        }
        let mut scope = Scope {
            source: Source::Application("second.exe".into()),
            ..Default::default()
        };
        let rows = sample.saved.records_in(Category::Text, false, &scope);
        assert_eq!(rows.len(), 251);
        assert!(rows.iter().all(|(id, _)| id % 2 == 1));
        let rev = sample.saved.saved_revision;
        sample.saved.recorded(1, None, false);
        assert_ne!(rev, sample.saved.saved_revision);
        assert_eq!(
            sample.saved.records_in(Category::Text, false, &scope).len(),
            250
        );
        scope.source = Source::Unknown;
        assert_eq!(
            sample.saved.records_in(Category::Text, false, &scope)[0].0,
            1
        );
    }
}
