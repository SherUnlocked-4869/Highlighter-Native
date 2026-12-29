//! TestPlatform only. The real gallery controls receive anonymous IDs, synthetic
//! pixels and an empty page. No catalog lookup, native window, clipboard or save.
use super::*;
use gallery::storyboard::{Problem, Sheet};
use gpui::{Bounds, MouseButton, Pixels, TestAppContext, VisualTestContext, point, size};
use std::sync::atomic::{AtomicBool, Ordering};

struct Frame(Entity<Gallery>);

impl Render for Frame {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().flex().flex_col().child(self.0.clone())
    }
}

// Preserve the production grid, dimensions, worker cancellation and hit tests.
// Nothing in this fixture decodes history files or draws platform fonts.
pub(super) fn synthetic_sheet(
    cells: Vec<(Item, String)>,
    columns: usize,
    numbered: bool,
    stop: &AtomicBool,
) -> Result<(Sheet, Vec<u8>), Problem> {
    if stop.load(Ordering::Acquire) {
        return Err("已取消拼图".into());
    }
    let labelled = numbered || cells.iter().any(|(_, caption)| !caption.trim().is_empty());
    let plan = Sheet::synthetic(
        cells.into_iter().map(|(item, _)| item).collect(),
        columns,
        labelled,
    )?;
    let (width, height) = plan.size();
    Ok((plan, vec![255; 4 * width as usize * height as usize]))
}

pub(super) fn page(
    app: &mut TestAppContext,
    width: f32,
    height: f32,
) -> (Entity<Gallery>, &mut VisualTestContext) {
    app.update(input::bind);
    let (frame, cx) = app.add_window_view(|w, cx| {
        let page = cx.new(|cx| {
            let query = input::field(cx, w, "搜索截图", "搜索截图", 2, String::new());
            query.update(cx, |v, _| v.compact = true);
            let view = Gallery::empty(w, cx, None, query, 0);
            w.focus(&view.focus, cx);
            view
        });
        Frame(page)
    });
    cx.simulate_resize(size(px(width), px(height)));
    cx.run_until_parked();
    let gallery = cx.update(|_, cx| frame.read(cx).0.clone());
    (gallery, cx)
}

pub(super) fn bounds(cx: &mut VisualTestContext, id: &'static str) -> Bounds<Pixels> {
    cx.run_until_parked();
    let area = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("missing {id}"));
    let viewport = cx.update(|w, _| w.viewport_size());
    assert!(
        area.size.width > px(3.) && area.size.height > px(3.),
        "collapsed {id}: {area:?}"
    );
    assert!(
        area.left() >= px(-1.)
            && area.top() >= px(-1.)
            && area.right() <= viewport.width + px(1.)
            && area.bottom() <= viewport.height + px(1.),
        "{id}: {area:?} outside {viewport:?}"
    );
    area
}

pub(super) fn click(cx: &mut VisualTestContext, id: &'static str) {
    let at = bounds(cx, id).center();
    cx.simulate_click(at, Default::default());
    cx.run_until_parked();
}

pub(super) fn escape(cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("escape");
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("escape").unwrap(),
    });
}

const BASE: [u8; 4] = [0, 0, 200, 255];
const LIGHT: [u8; 4] = [100, 100, 220, 255];
const OTHER: [u8; 4] = [0, 200, 0, 255];

#[test]
fn history_entry_preserves_filter_and_grid_positions_through_indexing() {
    use platform_win::locale::{Language, with_test_language};
    for language in Language::ALL {
        with_test_language(language, || {
            for width in [544., 584., 648., 782., 980.] {
                let mut app = TestAppContext::single();
                let (view, cx) = page(&mut app, width, 352.);
                let positions = |cx: &mut VisualTestContext| {
                    (
                        bounds(cx, "gallery-capacity"),
                        bounds(cx, "refresh-gallery"),
                        bounds(cx, "gallery-query-slot"),
                        bounds(cx, "select-shown"),
                        bounds(cx, "gallery-grid").origin,
                    )
                };
                cx.update(|_, cx| {
                    view.update(cx, |g, cx| {
                        g.busy = true; // Suppress thumbnail workers throughout the fixture.
                        g.loading = true;
                        assert!(!g.counts_known());
                        assert_eq!(g.result_count(), "—");
                        cx.notify();
                    })
                });
                let start = positions(cx);
                cx.update(|_, cx| {
                    view.update(cx, |g, cx| {
                        g.loading = false;
                        g.last_listing = Some(Err("无法读取截图历史目录"));
                        assert!(!g.counts_known());
                        assert_eq!(g.result_count(), "—");
                        cx.notify();
                    })
                });
                assert_eq!(start, positions(cx), "failed listing {language:?} {width}");
                cx.update(|_, cx| {
                    view.update(cx, |g, cx| {
                        g.loading = false;
                        g.last_listing = Some(Ok(()));
                        g.items = vec![Item::synthetic("first", 320, 180)];
                        g.rows = vec![0];
                        assert_eq!(g.result_count(), "1 / 1");
                        g.layout(false);
                        cx.notify();
                    })
                });
                assert_eq!(start, positions(cx), "initial listing {language:?} {width}");
                bounds(cx, "index-missing");
                cx.update(|_, cx| {
                    view.update(cx, |g, cx| {
                        g.items.push(Item::synthetic("second", 100, 100));
                        g.rows.push(1);
                        g.loaded = 1;
                        g.last_listing = Some(Err("无法读取截图历史目录"));
                        g.index.incomplete = true;
                        assert_eq!(g.result_count(), "1 / 2");
                        cx.notify();
                    })
                });
                assert_eq!(start, positions(cx), "cached listing {language:?} {width}");
                let index = bounds(cx, "index-missing");
                let more = bounds(cx, "more-shots");
                assert!(index.right() < more.left());
                assert!(bounds(cx, "gallery-grid").bottom() < more.top());
                click(cx, "more-shots");
                assert_eq!(start, positions(cx), "load more {language:?} {width}");
                assert!(cx.debug_bounds("more-shots").is_none());
                for (searching, partial) in [(true, false), (false, true), (false, false)] {
                    cx.update(|_, cx| {
                        view.update(cx, |g, cx| {
                            g.last_listing = Some(Ok(()));
                            g.index.searching = searching;
                            g.index.incomplete = partial;
                            if !searching {
                                g.items.clear();
                            }
                            g.rows.clear();
                            assert_eq!(g.result_count(), if searching { "—" } else { "0 / 0" });
                            g.layout(false);
                            cx.notify();
                        })
                    });
                    assert_eq!(
                        start,
                        positions(cx),
                        "search {language:?} {width} {searching} {partial}"
                    );
                }
            }
        });
    }
}

fn open_preview(app: &mut TestAppContext) -> (Entity<Gallery>, &mut VisualTestContext) {
    let (view, cx) = page(app, 680., 448.);
    cx.update(|w, cx| {
        view.update(cx, |g, cx| {
            let (width, height) = (450, 210);
            let item = Item::synthetic("stripes", width, height);
            let data = image::RgbaImage::from_fn(width, height, |x, _| {
                image::Rgba([BASE, LIGHT, OTHER][x as usize / 150])
            });
            g.preview = Some(Preview {
                document: item.clone(),
                item,
                index: 0,
                width,
                height,
                image: tile(data),
                tone: None,
                zoom: false,
                scroll: Default::default(),
                scroll_dpi: std::cell::Cell::new(w.scale_factor()),
            });
            w.focus(&g.focus, cx);
            cx.notify();
        })
    });
    cx.run_until_parked();
    (view, cx)
}

fn stripes(view: &Entity<Gallery>, cx: &mut VisualTestContext) -> [[u8; 4]; 3] {
    cx.update(|_, cx| {
        let p = view.read(cx).preview.as_ref().unwrap();
        let image = p.displayed_image();
        let bytes = image.as_bytes(0).unwrap();
        [75, 225, 375].map(|x| {
            let i = 4 * (105 * 450 + x);
            bytes[i..i + 4].try_into().unwrap()
        })
    })
}

#[test]
fn pick_on_the_rendered_image_hold_outside_and_escape_two_layers() {
    let mut app = TestAppContext::single();
    let (view, cx) = open_preview(&mut app);
    let original = [BASE, LIGHT, OTHER];
    assert_eq!(stripes(&view, cx), original);
    click(cx, "tone-enter");
    assert!(
        stripes(&view, cx)
            .iter()
            .all(|c| c[0] == c[1] && c[1] == c[2])
    );
    let image = bounds(cx, "history-image-zoom");
    let at = point(image.left() + image.size.width / 6., image.center().y);
    cx.simulate_click(at, Default::default());
    cx.run_until_parked();
    let similar = stripes(&view, cx);
    assert_eq!(&similar[..2], &original[..2]);
    assert_ne!(similar[2], OTHER);
    click(cx, "tone-exact");
    let exact = stripes(&view, cx);
    assert_eq!(exact[0], BASE);
    assert_ne!(exact[1], LIGHT);
    let at = bounds(cx, "tone-hold").center();
    cx.simulate_mouse_down(at, MouseButton::Left, Default::default());
    assert_eq!(stripes(&view, cx), original);
    cx.simulate_mouse_up(image.center(), MouseButton::Left, Default::default());
    assert_eq!(stripes(&view, cx), exact);
    escape(cx);
    assert_eq!(stripes(&view, cx), original);
    assert!(cx.debug_bounds("tone-enter").is_some());
    escape(cx);
    cx.update(|_, cx| assert!(view.read(cx).preview.is_none()));
}

#[test]
fn immediate_escape_after_entering_colors_returns_to_the_original() {
    let mut app = TestAppContext::single();
    let (view, cx) = open_preview(&mut app);
    click(cx, "tone-enter");
    escape(cx);
    assert_eq!(stripes(&view, cx), [BASE, LIGHT, OTHER]);
    assert!(cx.debug_bounds("tone-enter").is_some());
}

#[test]
fn narrow_preview_zoom_and_reset_keep_the_output_pixels() {
    let mut app = TestAppContext::single();
    let (view, cx) = open_preview(&mut app);
    cx.simulate_scale_factor_change(1.5);
    cx.simulate_resize(size(px(480.), px(320.)));
    click(cx, "tone-enter");
    let gray = stripes(&view, cx);
    let image = bounds(cx, "history-image-zoom");
    let port = bounds(cx, "history-viewport");
    assert!(
        image.bottom() <= port.bottom() + px(1.),
        "fit image {image:?} clipped by {port:?}"
    );
    let at = point(image.right() - image.size.width / 6., image.center().y);
    cx.simulate_click(at, Default::default());
    assert_eq!(stripes(&view, cx)[2], OTHER);
    let image = bounds(cx, "history-image-zoom");
    let port = bounds(cx, "history-viewport");
    assert!(
        image.bottom() <= port.bottom() + px(1.),
        "sample legend clips image {image:?} in {port:?}"
    );
    click(cx, "tone-zoom");
    cx.update(|_, cx| assert!(view.read(cx).preview.as_ref().unwrap().zoom));
    click(cx, "tone-reset");
    assert_eq!(stripes(&view, cx), gray);
    click(cx, "tone-exit");
    assert_eq!(stripes(&view, cx), [BASE, LIGHT, OTHER]);
    escape(cx);
    cx.update(|_, cx| assert!(view.read(cx).preview.is_none()));
}

fn open_sheet(app: &mut TestAppContext) -> (Entity<Gallery>, &mut VisualTestContext) {
    let (view, cx) = page(app, 790., 540.);
    cx.update(|_, cx| {
        view.update(cx, |g, cx| {
            g.items = ["north", "east", "west"]
                .map(|id| Item::synthetic(id, 160, 120))
                .into();
            g.selected = g
                .items
                .iter()
                .map(|item| item.document_id().to_owned())
                .collect();
            // Leave grid rows empty. There is nothing on disk to thumbnail.
            cx.notify();
        })
    });
    click(cx, "export-sheet");
    (view, cx)
}

#[test]
fn captions_follow_reordering_and_removal_without_changing_the_list_selection() {
    let mut app = TestAppContext::single();
    let (view, cx) = open_sheet(&mut app);
    let first = bounds(cx, "sheet-down-0");
    cx.simulate_click(
        point(first.center().x, first.bottom() + px(15.)),
        Default::default(),
    );
    cx.simulate_input("North 北");
    click(cx, "sheet-down-0");
    cx.update(|_, cx| {
        let rows = view.read(cx).sheet.as_ref().unwrap().captions(cx);
        assert_eq!(
            rows[1],
            ("north".into(), "North 北".into(), "North 北".into())
        );
    });
    click(cx, "sheet-columns-3");
    click(cx, "sheet-labels-0");
    click(cx, "sheet-remove-0");
    cx.update(|_, cx| {
        let review = view.read(cx).sheet.as_ref().unwrap();
        assert_eq!(review.test_layout(), (2, false));
        assert_eq!(
            review.captions(cx)[0],
            ("north".into(), "North 北".into(), "North 北".into())
        );
    });
    escape(cx);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    cx.update(|_, cx| {
        let g = view.read(cx);
        assert!(g.sheet.is_none());
        assert_eq!(
            g.picked()
                .into_iter()
                .map(|i| i.id().to_owned())
                .collect::<Vec<_>>(),
            ["north", "east", "west"]
        );
    });
}

#[test]
fn removing_the_last_row_preserves_escape_when_its_button_disappears() {
    let mut app = TestAppContext::single();
    let (view, cx) = open_sheet(&mut app);
    click(cx, "sheet-remove-2");
    cx.update(|_, cx| assert_eq!(view.read(cx).sheet.as_ref().unwrap().captions(cx).len(), 2));
    escape(cx);
    cx.update(|_, cx| assert!(view.read(cx).sheet.is_none()));
}

#[test]
fn removing_a_second_row_keeps_back_available_with_only_one_image() {
    let mut app = TestAppContext::single();
    let (view, cx) = open_sheet(&mut app);
    click(cx, "sheet-remove-2");
    click(cx, "sheet-remove-0");
    cx.update(|_, cx| assert_eq!(view.read(cx).sheet.as_ref().unwrap().captions(cx).len(), 1));
    assert!(cx.debug_bounds("sheet-preview").is_none());
    escape(cx);
    cx.update(|_, cx| assert!(view.read(cx).sheet.is_none()));
}

#[test]
fn a_cell_click_and_escape_return_to_the_same_sheet_before_leaving() {
    let mut app = TestAppContext::single();
    let (view, cx) = open_sheet(&mut app);
    cx.simulate_resize(size(px(480.), px(360.)));
    let stage = bounds(cx, "sheet-preview");
    let at = stage.center() - point(stage.size.width / 4., stage.size.width / 14.);
    cx.simulate_click(at, Default::default());
    cx.update(|_, cx| assert_eq!(view.read(cx).sheet.as_ref().unwrap().test_detail(), Some(0)));
    escape(cx);
    cx.update(|_, cx| assert_eq!(view.read(cx).sheet.as_ref().unwrap().test_detail(), None));
    click(cx, "sheet-back");
    cx.update(|_, cx| assert!(view.read(cx).sheet.is_none()));
}

#[test]
fn double_click_on_a_cell_does_not_dismiss_the_detail() {
    let mut app = TestAppContext::single();
    let (view, cx) = open_sheet(&mut app);
    let stage = bounds(cx, "sheet-preview");
    let at = stage.center() - point(stage.size.width / 4., stage.size.width / 14.);
    cx.simulate_click(at, Default::default());
    cx.update(|_, cx| assert_eq!(view.read(cx).sheet.as_ref().unwrap().test_detail(), Some(0)));
    second_click(cx, at);
    cx.update(|_, cx| assert_eq!(view.read(cx).sheet.as_ref().unwrap().test_detail(), Some(0)));
}

fn second_click(cx: &mut VisualTestContext, at: gpui::Point<Pixels>) {
    cx.simulate_event(gpui::MouseDownEvent {
        position: at,
        button: MouseButton::Left,
        modifiers: Default::default(),
        click_count: 2,
        first_mouse: false,
    });
    cx.simulate_event(gpui::MouseUpEvent {
        position: at,
        button: MouseButton::Left,
        modifiers: Default::default(),
        click_count: 2,
    });
}

#[test]
fn double_click_on_back_returns_to_the_sheet_and_keeps_unsaved_changes() {
    let mut app = TestAppContext::single();
    let (view, cx) = open_sheet(&mut app);
    click(cx, "sheet-labels-0");
    let stage = bounds(cx, "sheet-preview");
    let at = stage.center() - point(stage.size.width / 4., stage.size.width / 14.);
    cx.simulate_click(at, Default::default());
    cx.update(|_, cx| assert_eq!(view.read(cx).sheet.as_ref().unwrap().test_detail(), Some(0)));
    let back = bounds(cx, "sheet-back");
    let at = point(back.right() - px(12.), back.center().y);
    cx.simulate_click(at, Default::default());
    assert!(bounds(cx, "sheet-back").contains(&at));
    second_click(cx, at);
    cx.update(|_, cx| {
        let sheet = view
            .read(cx)
            .sheet
            .as_ref()
            .expect("back discarded unsaved sheet");
        assert_eq!(sheet.test_layout(), (2, false));
        assert_eq!(sheet.test_detail(), None);
    });
}

#[test]
fn escape_cancels_an_in_flight_preview_without_freeing_the_decode_slot() {
    let mut app = TestAppContext::single();
    let (view, cx) = page(&mut app, 880., 660.);
    let token = cx.update(|w, cx| {
        view.update(cx, |g, cx| {
            g.items = vec![Item::synthetic("later", 8, 8)];
            g.busy = true;
            // A busy viewer can receive another card click, but it never
            // requests thumbnails until the background job has finished.
            g.rows = vec![0];
            g.layout(false);
            w.focus(&g.focus, cx);
            cx.notify();
            g.viewer.begin()
        })
    });
    cx.run_until_parked();
    escape(cx);
    assert!(token.load(Ordering::Relaxed));
    cx.update(|_, cx| assert!(view.read(cx).busy));
    click(cx, "capture-preview-0");
    cx.update(|_, cx| {
        view.update(cx, |g, _| {
            assert!(g.busy && g.viewer.opening.is_some());
            assert_eq!(g.viewer.finish_open(), Some(("later".to_owned(), 0)));
            assert!(g.preview.is_none());
        })
    });
}

fn linked_page(app: &mut TestAppContext, count: u64) -> (Entity<Gallery>, &mut VisualTestContext) {
    let (view, cx) = page(app, 475., 360.);
    cx.update(|_, cx| {
        view.update(cx, |g, cx| {
            g.linked = Some(links::Inspector::synthetic(count));
            cx.notify();
        })
    });
    bounds(cx, "linked-list-0");
    (view, cx)
}

#[test]
fn last_group_of_linked_tasks_still_accepts_escape() {
    let mut app = TestAppContext::single();
    let (view, cx) = linked_page(&mut app, 21);
    click(cx, "links-next");
    bounds(cx, "linked-list-1");
    escape(cx);
    cx.update(|_, cx| assert!(view.read(cx).linked.is_none()));
}

#[test]
fn double_click_does_not_skip_a_group_of_linked_tasks() {
    let mut app = TestAppContext::single();
    let (view, cx) = linked_page(&mut app, 41);
    let at = bounds(cx, "links-next").center();
    cx.simulate_click(at, Default::default());
    bounds(cx, "linked-list-1");
    assert!(bounds(cx, "links-next").contains(&at));
    second_click(cx, at);
    bounds(cx, "linked-list-1");
    click(cx, "links-prev");
    bounds(cx, "linked-list-0");
    click(cx, "links-close");
    cx.update(|w, cx| {
        let g = view.read(cx);
        assert!(g.linked.is_none());
        assert!(g.focus.is_focused(w));
    });
}

#[test]
fn scrolling_through_one_group_does_not_hide_the_start_of_the_next() {
    let mut app = TestAppContext::single();
    let (_view, cx) = linked_page(&mut app, 41);
    let top = bounds(cx, "linked-summary").top();
    let center = bounds(cx, "linked-list-0").center();
    cx.simulate_event(gpui::ScrollEvent {
        position: center,
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-230.))),
        ..Default::default()
    });
    assert!(
        cx.debug_bounds("linked-summary")
            .is_none_or(|area| area.top() < top - px(10.))
    );
    click(cx, "links-next");
    bounds(cx, "linked-list-1");
    assert_eq!(bounds(cx, "linked-summary").top(), top);
}

// There is no actual cleanup request. The only simulated mouse action on
// this page is the specified navigation or exclusion control.
fn scrolled_cleanup(
    app: &mut TestAppContext,
    count: usize,
) -> (Entity<Gallery>, &mut VisualTestContext) {
    let (view, cx) = page(app, 680., 460.);
    cx.update(|_, cx| {
        view.update(cx, |g, cx| {
            g.cleanup = Some(capacity::Review::synthetic(count));
            cx.notify();
        })
    });
    let list = bounds(cx, "cleanup-group-0");
    let start = bounds(cx, "cleanup-row-0").top();
    cx.simulate_event(gpui::ScrollEvent {
        position: list.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-230.))),
        ..Default::default()
    });
    assert!(
        cx.debug_bounds("cleanup-row-0")
            .is_none_or(|area| area.top() < start - px(10.))
    );
    (view, cx)
}

fn check_cleanup_change(view: &Entity<Gallery>, cx: &mut VisualTestContext, exclude: bool) {
    let button = if exclude { "skip-linked" } else { "clean-next" };
    let at = bounds(cx, button).center();
    assert!(!bounds(cx, "clean-execute").contains(&at));
    cx.simulate_click(at, Default::default());
    let (list, first) = if exclude {
        assert!(cx.debug_bounds("skip-linked").is_none());
        assert!(cx.debug_bounds("clean-next").is_none());
        ("cleanup-group-0", "cleanup-row-0")
    } else {
        ("cleanup-group-1", "cleanup-row-10")
    };
    let top = bounds(cx, list).top();
    let first = cx.debug_bounds(first);
    escape(cx);
    cx.update(|_, cx| assert!(view.read(cx).cleanup.is_none()));
    assert!(
        first.is_some_and(|r| r.top() >= top),
        "{first:?} clipped at {top:?}"
    );
}

#[test]
fn cleanup_page_resets_scroll_and_accepts_escape_when_next_is_disabled() {
    let mut app = TestAppContext::single();
    let (view, cx) = scrolled_cleanup(&mut app, 20);
    check_cleanup_change(&view, cx, false);
}

#[test]
fn excluding_a_linked_capture_resets_scroll_and_accepts_escape() {
    let mut app = TestAppContext::single();
    let (view, cx) = scrolled_cleanup(&mut app, 11);
    check_cleanup_change(&view, cx, true);
}
