//! Real home controls and query projection. Hold the first reader in memory
//! to inspect each frame between clicking a period and publishing the answer.
use super::*;
use gpui::{TestAppContext, VisualTestContext};
use platform_win::locale::{Language, with_test_language};

fn sample(now: i64) -> husage::UsageData {
    let mut data = husage::UsageData::default();
    let source = UsageSource::ALL[0];
    data.sources
        .insert(source, SourceStatus::new(SourceState::Ok));
    for days in [2, 3, 10, 45] {
        data.buckets.push(husage::Bucket {
            source,
            model: "Example".into(),
            hour_start: now - days * 86400,
            totals: Totals {
                input_tokens: 100,
                total_tokens: 100,
                billable_total_tokens: 100,
                ..Default::default()
            },
            usage_precision: None,
        });
    }
    data
}

fn report(spec: &QuerySpec) -> Dashboard {
    Dashboard::build(&sample(spec.now), spec, false, None, 0, Ok(Vec::new())).unwrap()
}

fn dashboard(app: &mut TestAppContext) -> (Entity<Usage>, &mut VisualTestContext) {
    app.update(|cx| {
        input::bind(cx);
        cx.set_reduce_motion(false);
    });
    let (home, cx) = app.add_window_view(crate::home::fixture::sample);
    cx.simulate_resize(size(px(1024.), px(730.)));
    let usage = cx.update(|w, cx| {
        w.activate_window();
        home.update(cx, |home, cx| {
            home.page = 9;
            home.tab = 0;
            let usage = home.usage.clone().unwrap();
            home.usage_scroll = usage.read(cx).scroll_handle();
            usage.update(cx, |u, cx| {
                u.visible = true;
                u.enabled = true;
                // No actual store read or automatic scan. Queue requests behind
                // the current generation until the test releases the result.
                u.store = Some(husage::Store::at(
                    std::env::temp_dir().join("usage-fixture"),
                ));
                u.queries.running = true;
                let first = report(&u.make_spec().unwrap());
                u.receive(Ok(Answer::Page(Box::new(first))), cx);
            });
            cx.notify();
            usage
        })
    });
    cx.run_until_parked();
    (usage, cx)
}

fn click(cx: &mut VisualTestContext, name: &'static str) {
    let r = cx
        .debug_bounds(name)
        .unwrap_or_else(|| panic!("Missing {name}"));
    cx.simulate_click(r.center(), Default::default());
    cx.run_until_parked();
}

fn advance(cx: &mut VisualTestContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.update(|w, cx| w.simulate_next_frame(cx));
    cx.run_until_parked();
}

fn next_query(u: &mut Usage, previous: u64) -> (u64, QuerySpec) {
    let Finish::Start(generation, request) = u.queries.finish(previous) else {
        panic!("Missing replacement");
    };
    let View::Dashboard { spec, .. } = request.view else {
        panic!("Expected dashboard");
    };
    (generation, spec)
}

fn complete(page: &Entity<Usage>, cx: &mut VisualTestContext, previous: u64, period: Period) {
    cx.update(|_, cx| {
        page.update(cx, |u, cx| {
            let (generation, spec) = next_query(u, previous);
            assert_eq!(spec.period, period);
            let next = report(&spec);
            assert!(matches!(u.queries.finish(generation), Finish::Apply));
            u.receive(Ok(Answer::Page(Box::new(next))), cx);
        })
    });
    cx.run_until_parked();
}

fn hold(page: &Entity<Usage>, cx: &mut VisualTestContext) {
    cx.update(|_, cx| page.update(cx, |u, _| u.queries.running = true));
}

// Geometry alone cannot distinguish a same-sized placeholder or a faded chart.
fn painted(
    cx: &mut VisualTestContext,
    area: Bounds<gpui::Pixels>,
) -> Vec<(Bounds<gpui::ScaledPixels>, gpui::Hsla)> {
    cx.update(|w, _| {
        let rect = area.scale(w.scale_factor());
        w.painted_quads()
            .into_iter()
            .filter(|q| rect.contains(&q.bounds.center()))
            .filter_map(|q| {
                let fill = q.background.as_solid()?;
                (fill.a > 0.).then_some((q.bounds, fill))
            })
            .collect()
    })
}

fn total(u: &Usage) -> u64 {
    u.summary
        .as_ref()
        .unwrap()
        .totals
        .totals
        .billable_total_tokens
}

#[test]
fn switching_days_keeps_the_live_dashboard_until_the_new_totals_arrive() {
    let mut app = TestAppContext::single();
    let (page, cx) = dashboard(&mut app);
    let anchors = ["usage-metrics", "usage-trend", "usage-pricing-toggle"];
    let original = anchors.map(|id| cx.debug_bounds(id).unwrap());
    let contents = [original[0], original[1]].map(|rect| painted(cx, rect));
    assert!(contents.iter().all(|quads| quads.len() > 1));
    click(cx, "usage-period-2");
    let mut elapsed = 0;
    for ms in [0, 16, 149, 151, 900] {
        if ms > 0 {
            advance(cx, ms - elapsed);
            elapsed = ms;
        }
        assert!(cx.debug_bounds("usage-wait").is_none());
        for (rect, before) in original.iter().zip(&contents) {
            assert_eq!(&painted(cx, *rect), before, "paint changed at {ms}ms");
        }
        assert_eq!(
            cx.debug_bounds("usage-updating").is_some(),
            ms >= 150,
            "delay {ms}"
        );
        assert_eq!(
            anchors.map(|id| cx.debug_bounds(id)),
            original.map(Some),
            "delay {ms}"
        );
        cx.read(|cx| {
            let u = page.read(cx);
            assert_eq!(u.daily.as_ref().unwrap().rows.len(), 7);
            assert_eq!(total(u), 200);
            assert_eq!(u.filter.period, Period::Last7);
            assert_eq!(u.requested_filter().period, Period::Last30);
            assert!(!u.can_transfer());
        });
    }
    complete(&page, cx, 0, Period::Last30);
    assert!(cx.debug_bounds("usage-updating").is_none());
    cx.read(|cx| {
        let u = page.read(cx);
        assert_eq!(u.daily.as_ref().unwrap().rows.len(), 30);
        assert_eq!(total(u), 300);
        assert_eq!(u.filter.period, Period::Last30);
        assert!(u.pending_filter.is_none());
        assert!(u.can_transfer());
    });
    assert_eq!(cx.debug_bounds("usage-trend"), Some(original[1]));
}

#[test]
fn presets_keep_controls_and_charts_in_place_including_days_without_usage() {
    for language in Language::ALL {
        with_test_language(language, || {
            let mut app = TestAppContext::single();
            let (page, cx) = dashboard(&mut app);
            for width in [680., 800., 1024., 1440.] {
                cx.simulate_resize(size(px(width), px(730.)));
                cx.run_until_parked();
                let anchors = [
                    "usage-period-0",
                    "usage-period-1",
                    "usage-period-2",
                    "usage-period-3",
                    "usage-period-4",
                    "usage-period-5",
                    "usage-refresh",
                    "usage-metrics",
                    "usage-trend",
                ];
                let original = anchors.map(|id| cx.debug_bounds(id).unwrap());
                for (id, period, expected) in [
                    ("usage-period-3", Period::Last90, 400),
                    ("usage-period-4", Period::All, 400),
                    ("usage-period-0", Period::Today, 0),
                    ("usage-period-2", Period::Last30, 300),
                    ("usage-period-1", Period::Last7, 200),
                ] {
                    hold(&page, cx);
                    click(cx, id);
                    advance(cx, 200);
                    for (id, original) in anchors.into_iter().zip(original) {
                        assert_eq!(
                            cx.debug_bounds(id),
                            Some(original),
                            "{language:?} {width} {period:?} waiting {id}"
                        );
                    }
                    complete(&page, cx, 0, period);
                    assert_eq!(cx.read(|cx| total(page.read(cx))), expected);
                    assert_eq!(cx.debug_bounds("usage-no-matches").is_some(), expected == 0);
                    for (id, original) in anchors.into_iter().zip(original) {
                        assert_eq!(
                            cx.debug_bounds(id),
                            Some(original),
                            "{language:?} {width} {period:?} ready {id}"
                        );
                    }
                }
            }
        });
    }
}

#[test]
fn rapid_choices_and_filters_only_publish_the_final_combination() {
    let mut app = TestAppContext::single();
    let (page, cx) = dashboard(&mut app);
    click(cx, "usage-period-2");
    let first = cx.update(|_, cx| {
        page.update(cx, |u, _| {
            let (generation, spec) = next_query(u, 0);
            assert_eq!(spec.period, Period::Last30);
            generation
        })
    });
    click(cx, "usage-period-0");
    click(cx, "usage-period-3");
    let generation = cx.read(|cx| page.read(cx).queries.generation);
    click(cx, "usage-period-3");
    cx.update(|_, cx| {
        page.update(cx, |u, cx| {
            assert_eq!(generation, u.queries.generation);
            u.set_model(Some("Example".into()), cx);
            u.set_source(Some(UsageSource::ALL[0]), cx);
            u.set_project(Some(("sample".into(), "Sample".into())), cx);
            assert_eq!(u.requested_filter().project.as_deref(), Some("sample"));
            u.set_project(None, cx);
            assert!(u.filter.model.is_none() && u.filter.source.is_none());
            assert_eq!(u.filter.period, Period::Last7);
            assert_eq!(total(u), 200);
        })
    });
    complete(&page, cx, first, Period::Last90);
    advance(cx, 200);
    assert!(cx.debug_bounds("usage-updating").is_none());
    cx.read(|cx| {
        let u = page.read(cx);
        assert_eq!(u.filter.period, Period::Last90);
        assert_eq!(u.filter.source, Some(UsageSource::ALL[0]));
        assert_eq!(u.filter.model.as_deref(), Some("Example"));
        assert!(u.filter.project.is_none());
        assert_eq!(total(u), 400);
    });
}

#[test]
fn returning_to_the_current_choice_cancels_feedback_and_leaving_discards_the_read() {
    let mut app = TestAppContext::single();
    let (page, cx) = dashboard(&mut app);
    click(cx, "usage-period-2");
    advance(cx, 160);
    assert!(cx.debug_bounds("usage-updating").is_some());
    click(cx, "usage-period-1");
    assert!(cx.debug_bounds("usage-updating").is_none());
    cx.read(|cx| {
        let u = page.read(cx);
        assert_eq!(total(u), 200);
        assert!(u.pending_filter.is_none() && u.can_transfer());
    });
    click(cx, "usage-period-3");
    cx.update(|_, cx| {
        page.update(cx, |u, cx| {
            u.leave(cx);
            assert_eq!(u.filter.period, Period::Last90);
            assert!(u.pending_filter.is_none() && u.daily.is_none() && u.summary.is_none());
            assert!(matches!(u.queries.finish(0), Finish::Discard));
            assert!(!u.can_transfer());
        })
    });
}

#[test]
fn a_retry_never_pairs_the_failed_choice_with_the_previous_numbers() {
    let mut app = TestAppContext::single();
    let (page, cx) = dashboard(&mut app);
    click(cx, "usage-period-2");
    cx.update(|_, cx| {
        page.update(cx, |u, cx| {
            let (generation, _) = next_query(u, 0);
            assert!(matches!(u.queries.finish(generation), Finish::Apply));
            u.receive(Err("synthetic".into()), cx);
            assert!(u.state() == ViewState::LoadError);
            assert!(u.pending_filter.is_none() && !u.can_transfer());
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("usage-retry").is_some());
    // Retry just the query. The real retry button would also initiate a scan.
    hold(&page, cx);
    cx.update(|_, cx| {
        page.update(cx, |u, cx| {
            u.reload_queries(cx);
            assert!(u.state() == ViewState::Loading);
            assert!(u.daily.is_none() && u.summary.is_none());
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("usage-trend").is_none());
    complete(&page, cx, 0, Period::Last30);
    assert_eq!(cx.read(|cx| total(page.read(cx))), 300);
}

#[test]
fn custom_dates_are_confirmed_only_when_the_report_is_ready() {
    let mut app = TestAppContext::single();
    let (page, cx) = dashboard(&mut app);
    click(cx, "usage-period-5");
    let editing = cx.debug_bounds("usage-custom-range").unwrap();
    click(cx, "usage-range-apply");
    assert!(cx.debug_bounds("usage-range-applied").is_none());
    assert_eq!(cx.debug_bounds("usage-custom-range"), Some(editing));
    advance(cx, 180);
    assert!(cx.debug_bounds("usage-updating").is_some());
    assert_eq!(cx.read(|cx| total(page.read(cx))), 200);
    let original = cx.debug_bounds("usage-trend").unwrap();
    complete(&page, cx, 0, Period::Custom);
    assert!(cx.debug_bounds("usage-range-applied").is_some());
    assert_eq!(cx.debug_bounds("usage-trend"), Some(original));
    assert_eq!(cx.read(|cx| total(page.read(cx))), 300);
}

#[test]
fn the_background_reader_commits_disk_and_cached_results_without_a_late_wait_label() {
    let store = super::tests::TestStore::new();
    store.0.save(&sample(Usage::now())).unwrap();
    let mut app = TestAppContext::single();
    let (page, cx) = dashboard(&mut app);
    cx.update(|_, cx| {
        page.update(cx, |u, _| {
            u.store = Some(store.0.clone());
            assert!(matches!(u.queries.finish(0), Finish::Apply));
        })
    });
    for (id, period, expected, reads) in [
        ("usage-period-2", Period::Last30, 300, 1),
        ("usage-period-1", Period::Last7, 200, 1),
        ("usage-period-3", Period::Last90, 400, 2),
    ] {
        click(cx, id);
        cx.read(|cx| {
            let u = page.read(cx);
            assert_eq!(u.filter.period, period);
            assert_eq!(total(u), expected);
            assert_eq!(u.queries.cache.reads, reads);
            assert!(!u.querying() && u.pending_filter.is_none());
        });
        advance(cx, 200);
        assert!(cx.debug_bounds("usage-wait").is_none());
        assert!(cx.debug_bounds("usage-updating").is_none());
    }
}
