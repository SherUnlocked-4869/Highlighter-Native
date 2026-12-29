//! Test the production handlers with in-memory capture settings.
use super::*;
use gpui::{TestAppContext, VisualTestContext};
use std::cell::RefCell;

thread_local! {
    static WRITES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn save_memory(edit: Edit<'_>) -> Result<(), &'static str> {
    WRITES.with_borrow_mut(|writes| writes.push(edit.text()));
    match edit {
        Edit::Mask("invalid") => Err("无法保存截图选区遮罩"),
        Edit::Template("invalid") => Err("无法保存文件命名模板"),
        Edit::Watermark("invalid") | Edit::Opacity(33) => Err("水印设置保存失败"),
        Edit::HistoryLimit(333) => Err("无法保存历史数量上限"),
        _ => Ok(()),
    }
}

fn window(app: &mut TestAppContext) -> (Entity<Home>, &mut VisualTestContext) {
    app.update(|cx| {
        input::bind(cx);
        cx.set_reduce_motion(true);
    });
    let (home, cx) = app.add_window_view(|w, cx| {
        w.activate_window();
        let mut home = crate::home::fixture::sample(w, cx);
        home.page = 3;
        home.tab = 0;
        home.capture_form.fields.store = save_memory;
        home
    });
    cx.simulate_resize(size(px(680.), px(450.)));
    cx.run_until_parked();
    WRITES.take();
    (home, cx)
}

fn submit(
    home: &Entity<Home>,
    cx: &mut VisualTestContext,
    key: Key,
    value: &str,
    action: &str,
) -> Entity<input::TextInput> {
    let field = cx.read(|cx| {
        home.read(cx)
            .capture_form
            .input_for(key.labels().0)
            .unwrap()
            .clone()
    });
    cx.update(|w, cx| {
        field.update(cx, |f, cx| {
            f.focus_and_select_all(w, cx);
            f.replace_all(value, w, cx);
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes(action);
    cx.run_until_parked();
    field
}

#[test]
fn tab_in_a_long_page_reveals_the_next_editor_and_reverse_tab_brings_it_back() {
    let mut app = TestAppContext::single();
    let (home, cx) = window(&mut app);
    let [name, opacity] = cx.read(|cx| {
        [Key::Watermark, Key::Opacity].map(|key| {
            home.read(cx)
                .capture_form
                .input_for(key.labels().0)
                .unwrap()
                .clone()
        })
    });
    let scroll = cx.read(|cx| home.read(cx).settings_scroll().unwrap().clone());
    cx.update(|w, cx| w.focus(&name.focus_handle(cx), cx));
    cx.run_until_parked();
    for (key, selector, target) in [
        ("tab", "capture-input-水印不透明度", opacity),
        ("shift-tab", "capture-input-水印文字", name),
    ] {
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        cx.update(|w, cx| w.simulate_next_frame(cx));
        cx.run_until_parked();
        cx.update(|w, cx| assert!(target.focus_handle(cx).is_focused(w)));
        let rect = cx.debug_bounds(selector).unwrap();
        let visible = scroll.bounds();
        assert!(
            rect.top() >= visible.top() && rect.bottom() <= visible.bottom(),
            "{key}: {rect:?} outside {visible:?}"
        );
        cx.update(|w, _| {
            scroll.set_offset(gpui::point(px(0.), -scroll.max_offset().y));
            w.refresh();
        });
        cx.run_until_parked();
    }
    assert!(WRITES.take().is_empty());
}

#[test]
fn invalid_watermark_and_history_numbers_never_write_on_enter_or_tab() {
    let mut app = TestAppContext::single();
    let (home, cx) = window(&mut app);
    for (key, values, saved) in [
        (Key::Opacity, ["", "101", "150", "-4", "0.5", "50%"], "80"),
        (
            Key::HistoryLimit,
            ["", "9", "1001", "-1", "1e2", "1.5"],
            "100",
        ),
    ] {
        for value in values {
            let field = submit(&home, cx, key, value, "enter");
            cx.update(|w, cx| {
                assert_eq!(field.read(cx).query(), value);
                assert!(field.focus_handle(cx).is_focused(w));
                assert!(home.read(cx).message.is_none());
            });
            assert!(cx.debug_bounds(key.labels().0).is_some());
            cx.simulate_keystrokes("tab");
            cx.run_until_parked();
            cx.read(|cx| assert_eq!(field.read(cx).query(), value));
            submit(&home, cx, key, value, "escape");
            cx.read(|cx| assert_eq!(field.read(cx).query(), saved));
            assert!(cx.debug_bounds(key.labels().0).is_none());
        }
    }
    assert!(WRITES.take().is_empty());
}

#[test]
fn all_five_fields_save_once_preserve_failed_edits_and_restore_the_latest_commit() {
    let mut app = TestAppContext::single();
    let (home, cx) = window(&mut app);
    for (key, raw, expected, failure) in [
        (Key::Mask, " #fff ", "#fff", "invalid"),
        (Key::Template, " {app} ", "{app}", "invalid"),
        (Key::Watermark, " draft ", "draft", "invalid"),
        (Key::Opacity, "000", "0", "33"),
        (Key::HistoryLimit, "1000", "1000", "333"),
    ] {
        let field = submit(&home, cx, key, raw, "enter");
        cx.read(|cx| assert_eq!(field.read(cx).query(), expected));
        submit(&home, cx, key, raw, "enter");
        assert_eq!(WRITES.take(), [expected]);
        submit(&home, cx, key, failure, "enter");
        cx.read(|cx| assert_eq!(field.read(cx).query(), failure));
        assert!(cx.debug_bounds(key.labels().0).is_some());
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert_eq!(WRITES.take(), [failure]);
        cx.read(|cx| assert_eq!(field.read(cx).query(), expected));
        assert!(cx.debug_bounds(key.labels().0).is_none());
    }
    submit(&home, cx, Key::Opacity, "100", "tab");
    submit(&home, cx, Key::HistoryLimit, "10", "tab");
    assert_eq!(WRITES.take(), ["100", "10"]);
}
