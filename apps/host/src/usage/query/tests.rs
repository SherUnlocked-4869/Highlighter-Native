use super::*;
use crate::usage::PriceVersion;

#[test]
fn daily_heatmap_has_exact_inclusive_quarter_bands_even_above_f64_precision() {
    for (value, expected) in [
        (0, 0), (25, 1), (26, 2), (50, 2), (51, 3),
        (75, 3), (76, 4), (100, 4), (101, 4),
    ] {
        assert_eq!(heatmap_level(value, 100), expected);
    }
    assert_eq!(heatmap_level(1, 0), 0);
    assert_eq!(heatmap_level(1, 3), 2);
    for max in [u64::MAX - 3, u64::MAX] {
        for band in 1..=3u8 {
            let end = (u128::from(max) * u128::from(band) / 4) as u64;
            assert_eq!(heatmap_level(end, max), band);
            assert_eq!(heatmap_level(end + 1, max), band + 1);
        }
    }
}

#[test]
fn heatmap_model_counts_saturate_and_borrowed_ties_keep_source_order() {
    let now = time::day_start_epoch("2026-12-01", TimeZone::Utc).unwrap() + 3600;
    let mut data = UsageData::default();
    for (source, hour, amount) in [(Source::Dsh, now, u64::MAX), (Source::Codex, now, u64::MAX - 1), (Source::Codex, now - 1800, 5)] {
        data.buckets.push(Bucket {
            source, model: "shared".into(), hour_start: hour, usage_precision: None,
            totals: Totals { total_tokens: amount, billable_total_tokens: amount, ..Default::default() },
        });
    }
    for i in (0..8).rev() {
        data.buckets.push(Bucket {
            source: Source::Codex, model: format!("m{i}"), hour_start: now, usage_precision: None,
            totals: Totals { total_tokens: 1, ..Default::default() },
        });
    }
    let map = heatmap(&data, &QuerySpec::all(TimeZone::Utc, now), 1).unwrap();
    let day = map.weeks.iter().flatten().flatten().find(|day| day.value != 0).unwrap();
    assert_eq!((day.total_tokens, day.level, day.models.len(), day.more_models), (u64::MAX, 4, 8, 2));
    assert_eq!(day.models[0].source, Source::Codex);
    assert_eq!(day.models[1].source, Source::Dsh);
    assert_eq!(day.models[0].total_tokens, u64::MAX);
    assert_eq!(day.models[7].model, "m5");
}

#[test]
fn weekly_grid_respects_local_midnight_and_future_days_across_a_year_boundary() {
    for tz in [TimeZone::Utc, TimeZone::Fixed(345), TimeZone::Fixed(-275)] {
        let now = time::day_start_epoch("2027-01-01", tz).unwrap();
        let mut data = UsageData::default();
        for (hour_start, n) in [(now - 1, 7), (now, 5), (now + 86400, 99)] {
            data.buckets.push(Bucket {
                source: Source::Dsh, model: "model".into(), hour_start, usage_precision: None,
                totals: Totals { total_tokens: n, billable_total_tokens: n, ..Default::default() },
            });
        }
        let map = heatmap(&data, &QuerySpec::all(tz, now), 1).unwrap();
        assert_eq!((map.from.as_str(), map.to.as_str()), ("2026-12-28", "2027-01-03"));
        assert_eq!((map.max, map.active_days), (7, 2));
        let week = &map.weeks[0];
        assert_eq!(week[3].as_ref().unwrap().value, 7);
        assert_eq!(week[4].as_ref().unwrap().value, 5);
        assert!(week[5..].iter().all(Option::is_none));
    }
}

#[test]
fn activity_rollups_saturate_totals_categories_and_weekly_calls() {
    let now = time::day_start_epoch("2026-12-01", TimeZone::Utc).unwrap();
    let mut data = UsageData::default();
    data.details.status.insert(Source::Codex, DetailStatus::Ready);
    for (name, calls) in [("read", u64::MAX - 1), ("read_file", 4)] {
        data.details.activities.push(ActivityRow {
            source: Source::Codex, session: "s".into(), kind: "tool".into(), name: name.into(),
            calls, hour_start: now, ..Default::default()
        });
    }
    let details = summary(&data, &QuerySpec::all(TimeZone::Utc, now)).unwrap().details.unwrap();
    assert_eq!(details.tools.calls, u64::MAX);
    assert_eq!(details.tools.categories[0].calls, u64::MAX);
    assert_eq!(details.tools.weeks[0].calls["read"], u64::MAX);
    assert_eq!(details.skills.calls, 0);
}

#[test]
fn activity_limits_keep_all_calls_including_names_and_weeks_outside_the_display() {
    let epoch = time::day_start_epoch("2024-12-30", TimeZone::Utc).unwrap();
    let mut tools = Activities::default();
    let mut calendar = Calendar::new(TimeZone::Utc);
    let rows: Vec<_> = (0..106).rev().map(|i| ActivityRow {
        session: "s".into(), kind: "tool".into(), name: format!("mcp.task.{i:03}"),
        hour_start: epoch + i * 7 * 86400, calls: 1, ..Default::default()
    }).collect();
    for row in &rows { tools.add(row, &mut calendar); }
    let result = tools.finish();
    assert_eq!((result.calls, result.count, result.sessions), (106, 106, 1));
    assert_eq!(result.categories[0].calls, 106);
    assert_eq!(result.top.len(), 64);
    assert_eq!(result.top[63].name, "mcp.task.063");
    assert_eq!(result.weeks.len(), 104);
    assert_eq!(result.weeks[0].start, "2025-01-13");
    assert_eq!(result.weeks[0].calls["mcp"], 1);
}

#[test]
fn local_calendar_slots_check_exact_epoch_on_collision() {
    for zone in [TimeZone::Utc, TimeZone::Fixed(-275), TimeZone::Fixed(345)] {
        let mut clock = Calendar::new(zone);
        for epoch in [-900, 0, 1250, 1500, 1700, 32 * 86400, 0, 1, -900] {
            assert_eq!(
                clock.parts(epoch),
                Some((
                    time::zoned_day_index(epoch, zone),
                    time::zoned_hour(epoch, zone)
                ))
            );
        }
    }
}

#[test]
fn ranking_candidates_cover_cached_and_uncached_leaders_and_ties() {
    let now = time::day_start_epoch("2026-12-01", TimeZone::Utc).unwrap();
    let spec = QuerySpec::all(TimeZone::Utc, now);
    let mut data = UsageData::default();
    data.details.status.insert(Source::Codex, DetailStatus::Ready);
    for i in 0..=100 {
        let (total, cached, active) = if i == 100 { (900, 0, 1.) } else { (1000, 990, 60.) };
        data.details.sessions.push(SessionBucket {
            source: Source::Codex, session: format!("demo-{i:03}"), model: "m".into(),
            hour_start: now, first_at: now, last_at: now + 60, active_seconds: active,
            totals: Totals {
                input_tokens: total - cached, cached_input_tokens: cached,
                total_tokens: total, billable_total_tokens: total, conversation_count: 1,
                ..Default::default()
            },
            ..Default::default()
        });
    }
    let details = summary(&data, &spec).unwrap().details.unwrap();
    assert_eq!(details.session_count, 101);
    assert_eq!(details.session_ranks.len(), 101);
    assert_eq!(details.session_ranks.iter().map(|r| r.totals.display_total(false)).max(), Some(900));
    assert_eq!(details.session_ranks[0].id, "demo-000");
    data.details.sessions.pop();
    let details = summary(&data, &spec).unwrap().details.unwrap();
    assert_eq!(details.session_ranks.len(), 100);
    assert_eq!(details.session_ranks[99].id, "demo-099");
}

#[test]
fn bounded_session_candidates_match_full_sort_in_all_six_orders() {
    let now = time::day_start_epoch("2026-12-01", TimeZone::Utc).unwrap();
    let mut data = UsageData::default();
    let mut expected = Vec::new();
    // Shared IDs, repeated active times and tied prices straddle the cutoff.
    for source in [Source::Dsh, Source::Codex] {
        data.details.status.insert(source, DetailStatus::Ready);
        for i in (0..350u64).rev() {
            let id = format!("s{i:03}");
            let raw = 1000 + i;
            let input = i % 31 + 1;
            let totals = Totals {
                input_tokens: input, cached_input_tokens: raw - input, total_tokens: raw,
                billable_total_tokens: raw, conversation_count: 1, ..Default::default()
            };
            let active_seconds = (i % 7) as f64;
            data.details.sessions.push(SessionBucket {
                source, session: id.clone(), model: "m".into(), hour_start: now,
                first_at: now, last_at: now, active_seconds, totals, ..Default::default()
            });
            expected.push(DetailSession { source, id, active_seconds, totals, ..Default::default() });
        }
    }
    let mut details = summary(&data, &QuerySpec::all(TimeZone::Utc, now)).unwrap().details.unwrap();
    assert_eq!(details.session_count, 700);
    assert!(details.session_ranks.len() <= 600);
    for sort in SessionSort::ALL {
        for include in [true, false] {
            let cmp = |a: &DetailSession, b: &DetailSession| a.compare(b, sort, include);
            expected.sort_by(cmp);
            details.session_ranks.sort_unstable_by(cmp);
            for (actual, full) in details.session_ranks[..100].iter().zip(&expected) {
                assert_eq!((actual.source, &actual.id), (full.source, &full.id));
            }
        }
    }
}

#[test]
fn prices_and_ranks_keep_filter_scope_and_session_identity() {
    let now = time::day_start_epoch("2026-12-01", TimeZone::Utc).unwrap();
    let mut data = UsageData::default();
    for (source, project) in [(Source::Dsh, "b"), (Source::Codex, "a")] {
        data.details.status.insert(source, DetailStatus::Ready);
        for epoch in [now - 1800, now] {
            data.details.sessions.push(SessionBucket {
                source,
                session: "same".into(),
                project: project.into(),
                project_name: project.into(),
                model: "m".into(),
                hour_start: epoch,
                first_at: epoch,
                last_at: epoch + 5,
                totals: Totals {
                    input_tokens: 1000,
                    total_tokens: 1000,
                    billable_total_tokens: 1000,
                    ..Default::default()
                },
                ..Default::default()
            });
            data.details.activities.push(ActivityRow {
                source,
                session: "same".into(),
                project: project.into(),
                model: "unknown".into(),
                kind: "tool".into(),
                name: "read_file".into(),
                calls: 1,
                hour_start: epoch,
                ..Default::default()
            });
        }
    }
    data.prices.push(PriceVersion {
        model: "m".into(),
        effective_from: "2026-12-01".into(),
        input: 2.,
        ..Default::default()
    });
    let mut spec = QuerySpec::all(TimeZone::Utc, now);
    spec.model = Some("m".into());
    let all = summary(&data, &spec).unwrap().details.unwrap();
    assert_eq!(all.session_count, 2);
    assert_eq!(all.session_ranks[0].source, Source::Codex);
    assert_eq!(all.session_ranks[1].source, Source::Dsh);
    assert_eq!(all.tools.calls, 4);
    assert_eq!(all.tools.sessions, 2);
    spec.project = Some("b".into());
    let scoped = summary(&data, &spec).unwrap();
    assert_eq!(scoped.totals, breakdown(&data, &spec).unwrap().totals);
    assert_eq!(scoped.totals.cost_cny, Some(0.002));
    assert_eq!(scoped.totals.unpriced_models, 1);
    assert_eq!(scoped.rolling.active_days, 2);
    let details = scoped.details.unwrap();
    assert_eq!(details.project_count, 2);
    assert_eq!(details.session_ranks.len(), 1);
    assert_eq!(details.tools.calls, 2);
    assert_eq!(details.tools.weeks[0].start, "2026-11-30");
    assert_eq!(details.tools.weeks[0].calls["read"], 2);
}
