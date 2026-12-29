//! Render only synthetic batches. Page::show, request, and the readers are
//! never called. This also exercises the real merge and expiry logic.
use super::*;
use gpui::{TestAppContext, VisualTestContext, size};
use platform_win::locale::{Language, with_test_language};

fn input(names: &[&str]) -> Vec<Device> {
    names
        .iter()
        .map(|name| Device {
            name: (*name).to_owned(),
            level: Level::Percent(76),
            kind: Kind::Gamepad,
            container: None,
        })
        .collect()
}

#[test]
fn identical_captions_keep_separate_slots_and_removed_devices_leave_no_gaps() {
    let mut list = Readings::default();
    let mut order = Vec::new();
    list.show();
    let start = Instant::now();
    for (step, (received, expected)) in [
        (vec!["B", "A", "B"], vec!["B", "A", "B"]),
        (vec!["A", "B", "B", "C"], vec!["B", "A", "B", "C"]),
        (vec!["C", "B"], vec!["B", "C"]),
        (vec![], vec![]),
        (vec!["C", "A"], vec!["C", "A"]),
    ]
    .into_iter()
    .enumerate()
    {
        let now = start + Duration::from_secs(step as u64);
        assert!(list.start(now, true));
        for i in 0..READERS.len() {
            let devices = if i == 0 { input(&received) } else { vec![] };
            assert!(list.finish(
                i,
                now,
                Batch {
                    devices,
                    issue: None
                },
                now
            ));
        }
        let mut rows = list.rows(now);
        keep_card_positions(&mut order, &mut rows);
        assert_eq!(
            rows.iter()
                .map(|r| r.device.name.as_str())
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(order.len(), rows.len());
    }
}

#[test]
fn streamed_results_and_timestamps_do_not_relocate_existing_cards() {
    for language in Language::ALL {
        with_test_language(language, || {
            let mut app = TestAppContext::single();
            let (page, cx) = app.add_window_view(|_, cx| Page::new(cx));
            cx.simulate_resize(size(px(580.), px(625.)));
            let first = Instant::now();
            let update = |cx: &mut VisualTestContext, change: &dyn Fn(&mut Readings)| {
                cx.update(|_, cx| {
                    page.update(cx, |page, cx| {
                        change(&mut page.readings);
                        cx.notify();
                    })
                });
                cx.run_until_parked();
            };
            let slots = |cx: &mut VisualTestContext| {
                ["battery-card-B", "battery-card-F", "battery-refresh"].map(|id| {
                    cx.debug_bounds(id)
                        .unwrap_or_else(|| panic!("missing {id}"))
                })
            };
            update(cx, &|list| {
                list.show();
                assert!(list.start(first, false));
                assert!(list.progress(0, first, input(&["B", "C", "D", "E", "F"]), first));
            });
            let initial = slots(cx);
            assert!(initial[0].bottom() < initial[1].top());
            update(cx, &|list| {
                assert!(list.progress(0, first, input(&["A"]), first));
            });
            assert_eq!(slots(cx), initial, "earlier name {language:?}");
            update(cx, &|list| {
                for index in 0..READERS.len() {
                    let devices = match index {
                        0 => input(&["A", "B", "C", "D", "E", "F"]),
                        1 => input(&["New peripheral with a long caption"]),
                        _ => vec![],
                    };
                    assert!(list.finish(
                        index,
                        first,
                        Batch {
                            devices,
                            issue: None
                        },
                        first
                    ));
                }
            });
            assert_eq!(slots(cx), initial, "final batches {language:?}");
            let next = first + Duration::from_secs(1);
            update(cx, &|list| {
                assert!(list.start(next, true));
            });
            assert_eq!(slots(cx), initial, "refresh {language:?}");
            update(cx, &|list| {
                assert!(list.timeout(next));
            });
            assert_eq!(slots(cx), initial, "timeout {language:?}");
        });
    }
}
