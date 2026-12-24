use super::*;
use crate::usage::PriceVersion;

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
