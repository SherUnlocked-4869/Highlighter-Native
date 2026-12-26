use super::*;
use model::AlarmTime;

#[test]
fn custom_advance_fixed_and_quick_reminders_edit_independently() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1280.), px(900.)));
    click(cx, "准备材料");
    click(cx, "多次提醒");
    click(cx, "提前提醒");
    cx.simulate_input("2");
    click(cx, "小时");
    click(cx, "保存");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.dialog, Some(Dialog::Alarms(2)));
        assert_eq!(
            p.board.get(2).unwrap().alarms[0].when,
            AlarmTime::BeforeDue(120)
        );
    });
    click(cx, "定时提醒");
    click(cx, "明天");
    click(cx, "保存");
    let tomorrow = day(now()) + 1;
    cx.update(|_, cx| {
        let p = page.read(cx);
        let t = p.board.get(2).unwrap();
        assert_eq!(t.alarms[1].when, AlarmTime::Fixed(tomorrow * 1440 + 540));
        assert_eq!(t.remind, None);
        assert!(session::relevant_alert(t, now()));
    });
    click(cx, "提前提醒");
    click(cx, "提前 1 天");
    click(cx, "保存");
    click(cx, "设置截止时间");
    click(cx, "明天");
    click(cx, "确定");
    cx.update(|_, cx| {
        let p = page.read(cx);
        let t = p.board.get(2).unwrap();
        assert_eq!(t.alarm_count(), 3);
        assert_eq!(t.alarms[0].effective(t.due), t.due.map(|d| d - 120));
        assert_eq!(t.alarms[1].effective(t.due), Some(tomorrow * 1440 + 540));
        assert_eq!(t.alarms[2].effective(t.due), t.due.map(|d| d - 1440));
    });
    click(cx, "提前提醒");
    click(cx, "提前 1 天");
    click(cx, "保存");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert!(p.error.is_some());
        assert_eq!(p.dialog, Some(Dialog::Advance(2, None)));
        assert_eq!(p.board.get(2).unwrap().alarm_count(), 3);
    });
    click(cx, "取消");
    click(cx, "移除提醒");
    cx.update(|_, cx| assert_eq!(page.read(cx).board.get(2).unwrap().alarm_count(), 2));
    cx.simulate_keystrokes("escape");
    click(cx, "提醒");
    click(cx, "下周一");
    click(cx, "10 分钟后");
    click(cx, "确定");
    cx.update(|_, cx| {
        let t = page.read(cx).board.get(2).unwrap();
        assert_eq!(t.alarm_count(), 3);
        assert!(t.remind.is_some());
    });
}

#[test]
fn advance_waits_for_deadline_and_invalid_duration_does_not_commit() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1280.), px(860.)));
    click(cx, "待录入");
    click(cx, "多次提醒");
    click(cx, "提前提醒");
    cx.simulate_input("366");
    click(cx, "天");
    click(cx, "保存");
    cx.update(|_, cx| assert!(page.read(cx).error.is_some()));
    click(cx, "提前 15 分钟");
    click(cx, "保存");
    cx.update(|_, cx| {
        let t = page.read(cx).board.get(4).unwrap();
        assert_eq!(t.alarm_count(), 1);
        assert_eq!(t.reminders().next(), None);
    });
    click(cx, "设置截止时间");
    click(cx, "明天");
    click(cx, "确定");
    cx.update(|_, cx| {
        let t = page.read(cx).board.get(4).unwrap();
        assert_eq!(
            t.pending_reminders().next(),
            Some((day(now()) + 1) * 1440 + 1424)
        );
    });
}

#[test]
fn editing_and_clearing_one_fixed_reminder_leaves_the_others_untouched() {
    fixture();
    let t = parse_time("2030-04-02 14:30", false).unwrap().unwrap();
    {
        let mut board = LOCAL.lock().unwrap();
        let task = board.get_mut(2).unwrap();
        task.remind = Some(t - 100);
        task.alarms = vec![
            model::Alarm::new(AlarmTime::Fixed(t)),
            model::Alarm::new(AlarmTime::BeforeDue(30)),
        ];
    }
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1280.), px(900.)));
    click(cx, "准备材料");
    click(cx, "多次提醒");
    click(cx, "定时提醒 2030-04-02 14:30");
    click(cx, "清除");
    click(cx, "保存");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.dialog, Some(Dialog::Alarms(2)));
        let task = p.board.get(2).unwrap();
        assert_eq!(task.remind, Some(t - 100));
        assert_eq!(task.alarms.len(), 1);
        assert_eq!(task.alarms[0].when, AlarmTime::BeforeDue(30));
    });
    cx.simulate_keystrokes("escape ctrl-z");
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(page.read(cx).board.get(2).unwrap().alarm_count(), 3));
}
