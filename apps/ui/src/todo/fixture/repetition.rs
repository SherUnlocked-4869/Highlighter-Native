use super::*;

#[test]
fn repeat_trial_uses_the_current_interval_and_never_saves_on_refresh_or_cancel() {
    fixture();
    let before = load().unwrap();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1280.), px(900.)));
    click(cx, "准备材料");
    click(cx, "更多任务操作");
    click(cx, "设置重复");
    click(cx, "完成后按间隔重复");
    assert!(cx.debug_bounds("repeat-trial").is_some());
    for value in ["0", "3"] {
        cx.update(|w, cx| {
            let field = page.read(cx).form.extra.clone();
            input::sync_text(&field, value, w, cx);
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let p = page.read(cx);
            let summary = p.repeat_summary(2, cx);
            if value == "0" {
                assert!(summary.is_err());
            } else {
                assert_eq!(p.form.repeat_rule(cx), Ok(Some(Repeat::After(3))));
                assert!(
                    summary
                        .unwrap()
                        .contains(&format_time(p.form.trial.at() + 3 * 1440))
                );
            }
            assert_eq!(*p.board, before);
        });
    }
    click(cx, "刷新试算");
    click(cx, "取消");
    assert_eq!(load().unwrap(), before);
    cx.update(|_, cx| assert_eq!(page.read(cx).dialog, None));
}
