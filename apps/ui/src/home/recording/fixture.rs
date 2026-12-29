//! TestPlatform only, via tools/test-todo-ui.ps1 -Suite Recording. No product
//! window, library, capture device, user settings or system clipboard.
use super::*;
mod targets;
use gpui::{TestAppContext, VisualTestContext};
use host_recording::{AudioRoute, Clip, Project};

struct EditorFrame(Entity<Page>);

impl Render for EditorFrame {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .capture_key_down(cx.listener(|frame, event, w, cx| {
                if frame.0.update(cx, |page, cx| page.handle_key(event, w, cx)) {
                    cx.stop_propagation();
                }
            }))
            .child(self.0.clone())
    }
}

fn project(markers_ms: Vec<u64>) -> Project {
    let path = std::env::var("HN_RECORDING_TEST_CLIP")
        .expect("use tools/test-todo-ui.ps1 -Suite Recording");
    let source = std::path::Path::new(&path);
    assert_eq!(source.file_name().unwrap(), "silent-cuts.mp4");
    assert!(
        source
            .parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(".tmp-todo-view-tests-")
    );
    Project {
        id: "fixture".into(),
        name: "Synthetic".into(),
        path,
        width: 96,
        height: 64,
        duration_ms: 8000,
        markers_ms,
        tracks: vec!["system".into(), "microphone".into()],
        ..Default::default()
    }
}

fn load(page: &mut Page, item: Project, w: &mut Window, cx: &mut Context<Page>) {
    page.projects = vec![item.clone()];
    page.load_project(item, false, false, w, cx);
    // Test the editing controls and worker callbacks without enabling
    // autosave, starting playback or ticking the native decoder.
    page.player_tick = None;
    let p = page.player.as_mut().unwrap();
    p.stop_preview(cx);
    p.loading = false;
}

fn editor(app: &mut TestAppContext, item: Project) -> (Entity<Page>, &mut VisualTestContext) {
    app.update(input::bind);
    let (frame, cx) = app.add_window_view(move |w, cx| {
        let page = cx.new(|cx| {
            Page::with_settings(w, cx, std::ptr::null_mut(), RecordingSettings::default())
        });
        page.update(cx, |page, cx| load(page, item, w, cx));
        EditorFrame(page)
    });
    cx.simulate_resize(gpui::size(px(1040.), px(3800.)));
    cx.run_until_parked();
    let page = cx.update(|_, cx| frame.read(cx).0.clone());
    (page, cx)
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    cx.run_until_parked();
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("missing {id}"));
    assert!(
        b.size.width > px(3.) && b.size.height > px(3.),
        "collapsed {id}: {b:?}"
    );
    cx.simulate_click(b.center(), Default::default());
    cx.run_until_parked();
}

#[test]
fn project_type_dropdown_preserves_scope_and_resets_pagination() {
    let mut app = TestAppContext::single();
    app.update(input::bind);
    let (frame, cx) = app.add_window_view(|w, cx| {
        let page = cx.new(|cx| {
            let settings = RecordingSettings {
                save_directory: ".tmp-recording-fixture".into(),
                ..RecordingSettings::default()
            };
            let mut page = Page::with_settings(w, cx, std::ptr::null_mut(), settings);
            page.history_all = true;
            page
        });
        EditorFrame(page)
    });
    cx.simulate_resize(gpui::size(px(580.), px(2400.)));
    cx.run_until_parked();
    let page = cx.update(|_, cx| frame.read(cx).0.clone());
    let first = cx.debug_bounds("record-mode-0").unwrap();
    let last = cx.debug_bounds("record-mode-2").unwrap();
    assert!(first.bottom() < last.top());
    cx.simulate_resize(gpui::size(px(680.), px(2400.)));
    cx.run_until_parked();
    let first = cx.debug_bounds("record-mode-0").unwrap();
    let last = cx.debug_bounds("record-mode-2").unwrap();
    assert_eq!(first.top(), last.top());
    assert!(first.right() < last.left() && last.right() <= px(680.));
    let before = cx.debug_bounds("rec-filter").unwrap();
    click(cx, "rec-filter");
    assert_eq!(before, cx.debug_bounds("rec-filter").unwrap());
    let bounds = cx.debug_bounds("filter-panel").unwrap();
    assert!(bounds.right() < px(680.) && bounds.bottom() < px(2400.));
    cx.simulate_keystrokes("down escape");
    cx.run_until_parked();
    cx.update(|w, cx| {
        let state = page.read(cx);
        assert!(state.picker.trigger_focused(w));
        assert_eq!(state.history_filter, "");
    });
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    cx.update(|_, cx| page.update(cx, |state, _| state.history_page = 2));
    click(cx, "filter-option-2");
    cx.update(|_, cx| {
        let state = page.read(cx);
        assert_eq!(state.history_filter, "region");
        assert!(state.history_all && !state.picker.is_open());
        assert_eq!(state.history_page, 0);
    });
}

#[test]
fn silent_cuts_require_review_apply_as_one_edit_and_undo() {
    let mut app = TestAppContext::single();
    let (page, cx) = editor(&mut app, project(vec![]));
    click(cx, "idle-both");
    cx.update(|_, cx| {
        let p = page.read(cx).player.as_ref().unwrap();
        assert!(p.pauses.is_some(), "{:?}", p.idle_note);
        assert!(p.idle_cancel.is_none());
        assert_eq!(p.timeline.total(), 8000);
        assert!(!p.draft.pending());
    });
    click(cx, "pause-apply");
    cx.update(|_, cx| {
        assert_eq!(
            page.read(cx).player.as_ref().unwrap().timeline.total(),
            8000
        )
    });
    click(cx, "pause-pick-0");
    click(cx, "pause-pick-1");
    click(cx, "pause-apply");
    cx.update(|_, cx| {
        let p = page.read(cx).player.as_ref().unwrap();
        assert!(
            p.pauses.is_none() && p.idle_cancel.is_none(),
            "{:?}",
            p.idle_note
        );
        assert_eq!(p.timeline.clips.len(), 3);
        assert!(p.timeline.clips[1].contains(3000) && p.timeline.clips[1].contains(3100));
        assert!(
            (750..=980).contains(&p.timeline.total()),
            "{:?}",
            p.timeline.clips
        );
        assert!(p.draft.pending());
    });
    click(cx, "cut-2");
    cx.update(|_, cx| {
        assert_eq!(
            page.read(cx).player.as_ref().unwrap().timeline.clips,
            [Clip {
                start: 0,
                end: 8000
            }]
        )
    });
}

#[test]
fn worker_discard_after_cancel_revision_or_project_replacement() {
    let mut app = TestAppContext::single();
    let (page, cx) = editor(&mut app, project(vec![]));
    for action in 0..3 {
        cx.update(|w, cx| {
            page.update(cx, |page, cx| {
                page.analyze_pauses(cx);
                let p = page.player.as_mut().unwrap();
                assert!(p.idle_cancel.is_some());
                match action {
                    0 => p
                        .idle_cancel
                        .as_ref()
                        .unwrap()
                        .0
                        .store(true, Ordering::Release),
                    1 => p.changed(cx),
                    _ => load(page, project(vec![2000]), w, cx),
                }
            })
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let p = page.read(cx).player.as_ref().unwrap();
            assert!(p.pauses.is_none() && p.idle_cancel.is_none());
            assert_eq!(
                p.idle_note.as_deref(),
                match action {
                    0 => Some("已取消分析"),
                    1 => Some(pauses::changed()),
                    _ => None,
                }
            );
            assert_eq!(p.timeline.total(), 8000);
        });
    }
}

#[test]
fn missing_tracks_prompt_expires_on_other_seek_without_playback() {
    let mut app = TestAppContext::single();
    let (page, cx) = editor(&mut app, project(vec![]));
    cx.update(|_, cx| {
        page.update(cx, |page, _| {
            let p = page.player.as_mut().unwrap();
            p.audio.mix.system_mute = true;
            p.audio.reset();
            assert!(p.audio.route == AudioRoute::Confirm);
        })
    });
    click(cx, "idle-both");
    click(cx, "pause-listen-0");
    cx.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.player_tick = None;
            let p = page.player.as_ref().unwrap();
            assert_eq!(p.audio.prompt, Some(AudioAction::Audition));
            assert!(p.audition.is_some() && !p.playing);
            page.player_seek_to(1200, cx);
            let p = page.player.as_ref().unwrap();
            assert!(p.audio.prompt.is_none() && p.audition.is_none());
            assert!(!p.playing && !p.audio.preview_original);
        })
    });
    cx.run_until_parked();
}

#[test]
fn marker_tools_keep_both_clocks_and_drop_visit_state_on_switch() {
    let mut app = TestAppContext::single();
    let (page, cx) = editor(
        &mut app,
        project(vec![2000, 3000, 3500, 4000, 4500, 5800, 6900]),
    );
    cx.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.player.as_mut().unwrap().timeline.clips = vec![
                Clip {
                    start: 2000,
                    end: 3500,
                },
                Clip {
                    start: 4500,
                    end: 6900,
                },
            ];
            cx.notify();
        })
    });
    click(cx, "marker-chapters");
    assert!(cx.debug_bounds("chapter-name-3").is_some());
    assert!(cx.debug_bounds("chapter-name-4").is_none());
    click(cx, "chapter-name-1");
    assert!(cx.debug_bounds("chapter-set").is_some());
    cx.simulate_keystrokes("a b c enter");
    cx.run_until_parked();
    assert!(cx.debug_bounds("chapter-set").is_none());
    click(cx, "marker-intervals");
    click(cx, "interval-base-5");
    cx.update(|_, cx| {
        let p = page.read(cx).player.as_ref().unwrap();
        assert_eq!(p.position_ms, 0);
        assert_eq!(
            p.intervals.as_ref().unwrap().baseline(&p.markers),
            Some((6, 1100))
        );
        let chapters = p
            .chapters
            .as_ref()
            .unwrap()
            .text(&p.timeline.clips)
            .unwrap();
        assert_eq!(chapters.lines().nth(1), Some("00:00:01.000 abc"));
        assert!(!p.draft.pending() && !p.playing);
    });
    click(cx, "cut-4");
    click(cx, "cut-2");
    assert!(cx.debug_bounds("chapters-copy").is_none());
    click(cx, "chapter-reload");
    assert!(cx.debug_bounds("chapters-copy").is_some());
    assert!(cx.debug_bounds("interval-base-5").is_some());
    cx.update(|_, cx| {
        let p = page.read(cx).player.as_ref().unwrap();
        assert_eq!(
            p.intervals.as_ref().unwrap().baseline(&p.markers),
            Some((6, 1100))
        );
        let chapters = p
            .chapters
            .as_ref()
            .unwrap()
            .text(&p.timeline.clips)
            .unwrap();
        assert_eq!(chapters.lines().nth(1), Some("00:00:01.000 abc"));
    });
    cx.update(|w, cx| page.update(cx, |page, cx| load(page, project(vec![2000]), w, cx)));
    cx.run_until_parked();
    cx.update(|_, cx| {
        let p = page.read(cx).player.as_ref().unwrap();
        assert!(p.chapters.is_none() && p.intervals.is_none());
    });
    assert!(cx.debug_bounds("marker-intervals").is_none());
}
