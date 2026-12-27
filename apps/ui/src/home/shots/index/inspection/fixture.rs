//! Synthetic worker only. The preview, focus, clicks and result handling are
//! the same UI that handles a real single-image review.
use super::*;
use crate::home::shots::fixture::{bounds, click, escape, page};
use gpui::{TestAppContext, VisualTestContext};

pub(super) fn inspect(
    item: &mut Item,
    draft: Option<Arc<OcrDraft>>,
    stop: &AtomicBool,
) -> Result<Option<OcrDraft>, &'static str> {
    if stop.load(Ordering::Acquire) {
        return Err("已取消");
    }
    if draft.is_some() {
        // Simulate another revision appearing during the confirmation.
        return Err("截图或文字索引已变更，请重新核对");
    }
    Ok(Some(OcrDraft::synthetic(
        item.clone(),
        "说明\nSN-15084\n".repeat(250),
    )))
}

fn open(app: &mut TestAppContext) -> (Entity<Gallery>, &mut VisualTestContext) {
    let (view, cx) = page(app, 590., 384.);
    cx.update(|w, cx| {
        view.update(cx, |g, cx| {
            let mut item = Item::synthetic("sn", 1080, 14040);
            item.ocr = Ocr::Done(50);
            g.search = "sn-15".into();
            g.inspect_text(item, w, cx);
        });
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("inspect-save").is_none());
    (view, cx)
}

#[test]
fn a_fresh_read_shows_the_match_and_escape_keeps_the_old_index() {
    let mut app = TestAppContext::single();
    let (view, cx) = open(&mut app);
    click(cx, "inspect-start");
    bounds(cx, "inspect-save");
    cx.update(|_, cx| {
        let p = view.read(cx).index.inspection.as_ref().unwrap();
        assert_eq!(p.item.ocr, Ocr::Done(50));
        assert!(p.draft.as_ref().unwrap().scope().scaled());
        assert!(p.snippet.as_ref().unwrap().contains("SN-15084"));
    });
    escape(cx);
    cx.run_until_parked();
    cx.update(|_, cx| assert!(!view.read(cx).inspecting_text()));
}

#[test]
fn a_stale_confirmation_keeps_the_preview_and_can_be_cancelled() {
    let mut app = TestAppContext::single();
    let (view, cx) = open(&mut app);
    click(cx, "inspect-start");
    click(cx, "inspect-save");
    cx.update(|_, cx| {
        let p = view.read(cx).index.inspection.as_ref().unwrap();
        assert!(p.warning.is_some() && p.phase == Phase::Idle);
        assert!(p.draft.is_some());
        assert_eq!(p.item.ocr, Ocr::Done(50));
    });
    click(cx, "inspect-back");
    cx.update(|_, cx| assert!(!view.read(cx).inspecting_text()));
}

#[test]
fn a_cancelled_worker_cannot_replace_the_next_review() {
    let mut app = TestAppContext::single();
    let (view, cx) = open(&mut app);
    let old = cx.update(|w, cx| {
        view.update(cx, |g, cx| {
            g.run_inspection(false, cx);
            let token = g.index.inspection.as_ref().unwrap().cancel.clone();
            g.leave_inspection(cx);
            g.inspect_text(Item::synthetic("second", 1024, 720), w, cx);
            token
        })
    });
    cx.run_until_parked();
    assert!(old.load(Ordering::Acquire));
    cx.update(|_, cx| {
        let p = view.read(cx).index.inspection.as_ref().unwrap();
        assert_eq!(p.item.id(), "second");
        assert!(p.warning.is_none() && p.draft.is_none() && p.phase == Phase::Idle);
    });
}
