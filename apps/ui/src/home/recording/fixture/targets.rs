//! In-memory target lists only. Never call show, refresh, start or a
//! settings writer from this fixture.
use super::*;
use platform_win::locale::{Language, with_test_language};

fn workbench<'a>(
    app: &'a mut TestAppContext,
    width: f32,
    mode: &'static str,
) -> (Entity<Page>, &'a mut VisualTestContext) {
    app.update(input::bind);
    let (frame, cx) = app.add_window_view(move |w, cx| {
        EditorFrame(cx.new(|cx| {
            let settings = RecordingSettings {
                save_directory: ".tmp-recording-fixture".into(),
                last_mode: mode.to_owned(),
                audio_microphone: true,
                audio_microphone_device_id: "sample-input".into(),
                ..RecordingSettings::default()
            };
            let mut page = Page::with_settings(w, cx, std::ptr::null_mut(), settings);
            page.status_sync.refresh_targets = true;
            page
        }))
    });
    cx.simulate_resize(gpui::size(px(width), px(2400.)));
    cx.run_until_parked();
    let page = cx.update(|_, cx| frame.read(cx).0.clone());
    (page, cx)
}

fn supply(view: &Entity<Page>, cx: &mut VisualTestContext, count: u8) {
    cx.update(|_, cx| {
        view.update(cx, |p, cx| {
            p.status_sync.refresh_targets = false;
            p.status_known = true;
            p.microphones = vec![host_recording::MicrophoneInfo {
                id: "sample-input".into(),
                name: "Sample microphone".into(),
            }];
            if p.mode == "window" {
                p.windows = (0..count)
                    .map(host_recording::WindowInfo::synthetic)
                    .collect();
            } else {
                p.monitors = (0..count)
                    .map(|i| host_recording::MonitorInfo {
                        id: format!("S{i}"),
                        name: format!("Display {i}"),
                        width: 1920,
                        height: 1080,
                        primary: i == 0,
                        scale_percent: 125,
                    })
                    .collect();
                p.selected = "S0".into();
            }
            cx.notify();
        })
    });
    cx.run_until_parked();
}

#[test]
fn target_rows_hold_the_sound_controls_steady_for_empty_and_long_lists() {
    for language in Language::ALL {
        with_test_language(language, || {
            for width in [580., 680., 960., 1240.] {
                for mode in ["window", "display"] {
                    let mut app = TestAppContext::single();
                    let (page, cx) = workbench(&mut app, width, mode);
                    cx.update(|_, cx| {
                        let p = page.read(cx);
                        let summary = p.source_summary();
                        for error in ["请重新选择显示器", "请先选择要录制的窗口", "已选设备不可用"]
                        {
                            assert!(!summary.contains(tr(error)), "{summary}");
                        }
                        assert_eq!(p.unresolved_device("已选设备不可用"), tr("正在读取…"));
                    });
                    let bounds = |cx: &mut VisualTestContext| {
                        [
                            "record-mode-0",
                            "refresh-targets",
                            "record-mic-device",
                            "record-quality",
                        ]
                        .map(|id| {
                            cx.debug_bounds(id)
                                .unwrap_or_else(|| panic!("missing {id}"))
                        })
                    };
                    let initial = bounds(cx);
                    cx.executor()
                        .advance_clock(std::time::Duration::from_millis(151));
                    cx.run_until_parked();
                    assert_eq!(initial, bounds(cx));
                    for n in [0, 1, if mode == "window" { 48 } else { 6 }] {
                        supply(&page, cx, n);
                        assert_eq!(initial, bounds(cx), "{width} {language:?} {mode} {n}");
                        if n > 1 {
                            let all = cx.debug_bounds("record-targets-all").unwrap();
                            assert!(all.right() < initial[1].left());
                            let first = if mode == "window" {
                                "record-window-0"
                            } else {
                                "record-display-0"
                            };
                            let card = cx.debug_bounds(first).unwrap();
                            assert!(all.bottom() < card.top());
                            assert!(card.bottom() < initial[2].top());
                        }
                    }
                }
            }
        });
    }
}

#[test]
fn a_filtered_window_is_shown_in_the_last_slot_and_refresh_closes_old_choices() {
    let mut app = TestAppContext::single();
    let (page, cx) = workbench(&mut app, 680., "window");
    supply(&page, cx, 48);
    let first = cx.debug_bounds("record-window-0").unwrap();
    let last = cx.debug_bounds("record-window-1").unwrap();
    let sound = cx.debug_bounds("record-mic-device").unwrap();
    assert!(cx.debug_bounds("record-window-47").is_none());
    click(cx, "record-targets-all");
    let popup = cx.debug_bounds("filter-panel").unwrap();
    cx.simulate_input("Sample 47");
    cx.run_until_parked();
    assert_eq!(Some(popup), cx.debug_bounds("filter-panel"));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(cx.debug_bounds("filter-panel").is_none());
    assert_eq!(cx.debug_bounds("record-window-0"), Some(first));
    assert_eq!(cx.debug_bounds("record-window-47"), Some(last));
    assert_eq!(cx.debug_bounds("record-mic-device"), Some(sound));
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.selected_window, p.windows[47].handle);
        assert!(p.source_summary().contains("Sample 47"));
        assert!(!p.status.active());
    });
    click(cx, "record-targets-all");
    assert!(cx.debug_bounds("filter-panel").is_some());
    cx.update(|_, cx| {
        page.update(cx, |p, cx| {
            p.status_sync.refresh_targets = true;
            cx.notify();
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("filter-panel").is_none());
    assert_eq!(cx.debug_bounds("record-window-47"), Some(last));
    click(cx, "record-window-0");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.selected_window, p.windows[47].handle);
    });
}
