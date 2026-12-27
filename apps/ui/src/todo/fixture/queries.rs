use super::*;
use model::DateRange;

fn date(s: &str) -> i64 {
    day(parse_time(s, false).unwrap().unwrap())
}

fn set_month(page: &Entity<Page>, cx: &mut VisualTestContext) {
    cx.update(|_, cx| {
        page.update(cx, |p, cx| {
            p.at = date("2026-12-26") * 1440;
            cx.notify();
        })
    });
    cx.run_until_parked();
}

#[test]
fn query_controls_stay_in_the_workbench_and_open_two_months_without_reflow() {
    fixture();
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    for (width, height) in [
        (680., 450.),
        (800., 450.),
        (959., 720.),
        (960., 720.),
        (1024., 730.),
        (1440., 900.),
    ] {
        cx.simulate_resize(size(px(width), px(height)));
        set_month(&page, cx);
        let area = cx.debug_bounds("todo-task-area").unwrap();
        let fields = cx.debug_bounds("todo-query-fields").unwrap();
        let mut edge = cx.debug_bounds("今日完成").unwrap().right();
        for label in ["只看星标", "近 7 天（含逾期）"] {
            let b = cx.debug_bounds(label).unwrap();
            assert!(
                b.left() >= edge
                    && b.top() >= area.bottom()
                    && b.right() <= area.right() + px(1.)
                    && b.bottom() <= px(height),
                "{width} {label} {b:?} {area:?}"
            );
            edge = b.right();
        }
        for selector in [
            "query-keyword",
            "标签",
            "截止时间区间",
            "创建时间区间",
            "清除筛选",
        ] {
            let b = cx.debug_bounds(selector).unwrap();
            assert!(
                b.left() >= fields.left() - px(1.)
                    && b.right() <= fields.right() + px(1.)
                    && b.bottom() <= area.top(),
                "{width} {selector} {b:?} {fields:?}"
            );
            assert!(
                b.size.width >= px(if selector == "清除筛选" { 25. } else { 70. }),
                "{width} {selector} {b:?}"
            );
        }
        click(cx, "截止时间区间");
        let popup = cx.debug_bounds("range-calendar").expect("two months");
        assert!(
            popup.left() >= px(0.) && popup.right() <= px(width) && popup.bottom() <= px(height),
            "{width} {height} {popup:?}"
        );
        assert_eq!(cx.debug_bounds("todo-task-area"), Some(area));
        let left = cx.debug_bounds("2026-12-31").unwrap();
        let right = cx.debug_bounds("2027-01-01").unwrap();
        assert!(
            left.right() < right.left()
                && popup.contains(&left.center())
                && popup.contains(&right.center())
        );
        click(cx, "下一年");
        assert!(cx.debug_bounds("2028-01-01").is_some());
        click(cx, "上一年");
        click(cx, "2027-01-01");
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        cx.update(|_, cx| {
            let p = page.read(cx);
            assert!(p.filter.due_range.is_none() && p.menu.is_none());
        });
    }
}

#[test]
fn quick_filters_keep_overdue_and_six_more_days_and_round_trip_together() {
    fixture();
    let today = day(now());
    {
        let mut b = Board::default();
        let list = b.add_list("时间边界", 1).unwrap();
        for (title, due, star) in [
            ("上周", Some((today - 8) * 1440), true),
            ("今日", Some(today * 1440), false),
            ("第七天", Some((today + 7) * 1440 - 1), true),
            ("第八天", Some((today + 7) * 1440), true),
            ("无截止", None, true),
        ] {
            b.add(Task {
                title: title.into(),
                due,
                star,
                list,
                ..Default::default()
            })
            .unwrap();
        }
        *LOCAL.lock().unwrap() = b;
    }
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1000.), px(830.)));
    let ids = |cx: &mut VisualTestContext| {
        let mut ids = cx.update(|_, cx| page.read(cx).rows.ids.clone());
        ids.sort_unstable();
        ids
    };
    click(cx, "近 7 天（含逾期）");
    assert_eq!(ids(cx), [2, 3, 4]);
    click(cx, "只看星标");
    assert_eq!(ids(cx), [2, 4]);
    click(cx, "近 7 天（含逾期）");
    assert_eq!(ids(cx), [2, 4, 5, 6]);
    click(cx, "只看星标");
    assert_eq!(ids(cx).len(), 5);
    click(cx, "时间边界");
    click(cx, "近 7 天（含逾期）");
    click(cx, "只看星标");
    click(cx, "更多操作");
    click(cx, "保存当前筛选");
    cx.simulate_input("近期星标");
    click(cx, "保存");
    click(cx, "清除筛选");
    assert_eq!(ids(cx).len(), 5);
    cx.update(|_, cx| assert_eq!(page.read(cx).filter.list, Some(1)));
    click(cx, "更多操作");
    click(cx, "常用筛选");
    click(cx, "近期星标");
    assert_eq!(ids(cx), [2, 4]);
    click(cx, "日历");
    assert_eq!(ids(cx), [2, 4]);
    click(cx, "列表");
    click(cx, "取消星标");
    assert_eq!(ids(cx).len(), 1);
    click(cx, "撤销上次操作");
    assert_eq!(ids(cx), [2, 4]);
    click(cx, "清除筛选");
    assert_eq!(ids(cx).len(), 5);
}

#[test]
fn keyword_tag_and_both_ranges_intersect_and_round_trip_as_a_saved_filter() {
    fixture();
    let a = date("2026-12-31");
    let b = a + 1;
    {
        let mut board = LOCAL.lock().unwrap();
        let item = board.get_mut(2).unwrap();
        item.due = Some(b * 1440 + 1439);
        item.created = Some(a * 1440);
        item.tags = vec!["采购".into()];
        let item = board.get_mut(4).unwrap();
        item.due = Some(a * 1440);
        item.created = None;
        item.notes = "材料清单".into();
        item.tags = vec!["采购".into()];
    }
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1080.), px(780.)));
    click(cx, "query-keyword");
    cx.simulate_input("材料");
    click(cx, "标签");
    click(cx, "#采购");
    set_month(&page, cx);
    click(cx, "截止时间区间");
    click(cx, "2027-01-01");
    click(cx, "2026-12-31");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.filter.due_range, Some(DateRange::between(a, b)));
        assert_eq!(p.filter.tag, "采购");
        assert_eq!(p.filter.query, "材料");
        assert_eq!(p.rows.ids.len(), 2);
    });
    set_month(&page, cx);
    click(cx, "创建时间区间");
    click(cx, "2026-12-31");
    click(cx, "确定");
    cx.update(|_, cx| assert_eq!(page.read(cx).rows.ids, [2]));
    click(cx, "截止时间区间");
    click(cx, "2026-12-02");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|_, cx| {
        assert_eq!(
            page.read(cx).filter.due_range,
            Some(DateRange::between(a, b))
        )
    });
    click(cx, "更多操作");
    click(cx, "保存当前筛选");
    cx.simulate_input("跨年物料");
    click(cx, "保存");
    click(cx, "清除筛选");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.filter, Filter::default());
        assert_eq!(p.search.read(cx).query(), "");
    });
    click(cx, "更多操作");
    click(cx, "常用筛选");
    click(cx, "跨年物料");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.search.read(cx).query(), "材料");
        assert_eq!(p.filter.due_range, Some(DateRange::between(a, b)));
        assert_eq!(p.filter.created_range, Some(DateRange::between(a, a)));
        assert_eq!(p.rows.ids, [2]);
    });
    click(cx, "创建时间区间");
    click(cx, "清除");
    cx.update(|_, cx| assert_eq!(page.read(cx).rows.ids.len(), 2));
}

#[test]
fn clearing_fields_keeps_the_list_and_trash_can_filter_by_its_own_tags() {
    fixture();
    {
        let mut b = LOCAL.lock().unwrap();
        b.get_mut(4).unwrap().trash = Some(now());
        b.get_mut(4).unwrap().tags = vec!["已回收".into()];
        b.get_mut(2).unwrap().tags = vec!["材料".into()];
    }
    let mut app = TestAppContext::single();
    let (page, cx) = panel(&mut app, Surface::Main);
    cx.simulate_resize(size(px(1200.), px(880.)));
    click(cx, "本地合成");
    click(cx, "query-keyword");
    cx.simulate_input("没有匹配项");
    click(cx, "清除筛选");
    cx.update(|_, cx| {
        let p = page.read(cx);
        assert_eq!(p.filter.list, Some(1));
        assert_eq!(p.rows.ids.len(), 2);
        assert!(p.search.read(cx).query().is_empty());
    });
    click(cx, "回收站");
    click(cx, "标签");
    assert!(cx.debug_bounds("#材料").is_none());
    click(cx, "#已回收");
    cx.update(|_, cx| assert_eq!(page.read(cx).rows.ids, [4]));
    click(cx, "截止时间区间");
    click(cx, "下个月");
    cx.simulate_click(gpui::point(px(2.), px(10.)), Default::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("range-calendar").is_none());
    cx.update(|_, cx| assert!(page.read(cx).filter.due_range.is_none()));
}
