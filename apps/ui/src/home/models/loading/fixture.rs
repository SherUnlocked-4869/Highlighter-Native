//! The two reads are controlled independently. No credential, file,
//! provider or platform service is touched.
use super::*;
use gpui::{TestAppContext, VisualTestContext, size};
use std::time::Duration;

type ResultTx = async_channel::Sender<Result<ModelSettings, String>>;

fn delayed(app: &mut TestAppContext) -> (Entity<Models>, ResultTx, &mut VisualTestContext) {
    app.update(input::bind);
    let (tx, rx) = async_channel::bounded(1);
    let (models, cx) = app.add_window_view(move |w, cx| {
        let mut page = Models::empty(w, cx);
        let pending = cx.background_spawn(async move { rx.recv().await.unwrap() });
        page.read_providers(pending, w, cx);
        page
    });
    cx.simulate_resize(size(px(730.), px(580.)));
    cx.run_until_parked();
    (models, tx, cx)
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    let rect = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("missing {id}"));
    cx.simulate_click(rect.center(), Default::default());
    cx.run_until_parked();
}

#[test]
fn slow_read_keeps_the_latest_tab_and_search_target_without_default_actions() {
    let mut app = TestAppContext::single();
    let (models, tx, cx) = delayed(&mut app);
    let provider = cx.debug_bounds("models-providers").unwrap();
    for id in [
        "save-providers",
        "add-provider",
        "first-provider",
        "reload-models",
        "models-waiting",
    ] {
        assert!(cx.debug_bounds(id).is_none(), "premature {id}");
    }
    cx.executor().advance_clock(Duration::from_millis(151));
    cx.run_until_parked();
    assert!(cx.debug_bounds("models-waiting").is_some());
    click(cx, "models-features");
    click(cx, "models-providers");
    click(cx, "models-features");
    cx.update(|w, cx| {
        models.update(cx, |m, cx| {
            assert!(m.cards.is_empty() && m.saved.providers.is_empty());
            assert_eq!(m.rail_model().as_deref(), Some("读取中…"));
            assert!(m.loading.as_ref().unwrap().features());
            let scroll = gpui::ScrollHandle::new();
            m.locate("模型 ID", &scroll, w, cx);
            m.locate("功能模型", &scroll, w, cx);
        })
    });
    assert!(tx.try_send(Ok(ModelSettings::default())).is_ok());
    cx.run_until_parked();
    assert!(cx.debug_bounds("models-waiting").is_none());
    assert_eq!(cx.debug_bounds("models-providers"), Some(provider));
    assert!(cx.debug_bounds("save-features").is_some());
    cx.update(|_, cx| {
        let m = models.read(cx);
        assert!(m.loading.is_none() && m.features.is_some());
        assert_eq!(
            m.hit.as_ref().map(search::Highlight::label),
            Some("功能模型")
        );
    });
}

#[test]
fn failed_read_offers_retry_and_keeps_a_cleared_search_target_cleared() {
    let mut app = TestAppContext::single();
    let (models, tx, cx) = delayed(&mut app);
    cx.update(|w, cx| {
        models.update(cx, |m, cx| {
            m.locate("添加供应商", &gpui::ScrollHandle::new(), w, cx);
            m.clear_hit();
        })
    });
    assert!(tx.try_send(Err("无法读取当前用户的设置".into())).is_ok());
    cx.run_until_parked();
    assert!(cx.debug_bounds("add-provider").is_none());
    assert!(cx.debug_bounds("first-provider").is_none());
    cx.update(|_, cx| {
        let m = models.read(cx);
        assert!(m.cards.is_empty() && m.hit.is_none() && m.rail_model().is_none());
    });
    click(cx, "reload-models");
    assert!(cx.debug_bounds("add-provider").is_some());
    assert!(cx.debug_bounds("reload-models").is_none());
    cx.update(|_, cx| assert!(!models.read(cx).cards.is_empty()));
}

#[test]
fn abandoned_label_read_cannot_reopen_features_or_replace_filter_text() {
    let mut app = TestAppContext::single();
    let (models, tx, cx) = delayed(&mut app);
    let filter = cx.update(|w, cx| {
        let filter = models.read(cx).filter.clone();
        input::sync_text(&filter, "test", w, cx);
        filter
    });
    assert!(tx.try_send(Ok(ModelSettings::default())).is_ok());
    cx.run_until_parked();
    let (tx, rx) = async_channel::bounded(1);
    cx.update(|w, cx| {
        models.update(cx, |m, cx| {
            let labels = cx.background_spawn(async move {
                let _ = rx.recv().await;
                Ok(features::builtins())
            });
            m.read_labels(labels, w, cx);
            m.locate("功能模型", &gpui::ScrollHandle::new(), w, cx);
            cx.notify();
        })
    });
    cx.run_until_parked();
    click(cx, "models-providers");
    let _ = tx.try_send(());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let m = models.read(cx);
        assert!(m.features.is_none() && m.hit.is_none() && m.loading.is_none());
        assert_eq!(m.filter, filter);
        assert_eq!(value(&filter, cx), "test");
    });
}
