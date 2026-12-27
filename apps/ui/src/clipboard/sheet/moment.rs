//! Selection-only, transient date conversion. This module never fetches
//! another record, reads a clock on render, or falls through to whole-row copy.
use super::*;
use platform_win::locale::pick;
use time::{Problem, Unit, Value};

mod time;

pub(super) struct Moment {
    id: usize,
    recorded: u64,
    source: Option<Arc<str>>,
    policy: prefs::ClipboardPolicy,
    range: Range<usize>,
    input: String,
    unit: Unit,
    result: Result<Value, Problem>,
}

impl Sheet {
    fn moment_text(&self) -> Option<&str> {
        if self.drag.is_some() || self.ocr.is_some() || self.load.is_some() || self.error.is_some()
        {
            return None;
        }
        self.text.get(self.range()).filter(|s| !s.is_empty())
    }

    fn moment_for(&self, item: &Item) -> Option<&Moment> {
        let view = self.moment.as_ref()?;
        if item.id != view.id
            || item.source != view.source
            || item.recorded != view.recorded
            || view.range != self.range()
            || self.moment_text()? != view.input
        {
            return None;
        }
        Some(view)
    }

    fn moment_result(&self, item: &Item, policy: &prefs::ClipboardPolicy) -> Option<&str> {
        let view = self.moment_for(item)?;
        if &view.policy != policy || task_transfer::permitted(item, policy).is_err() {
            return None;
        }
        Some(view.result.as_ref().ok()?.local.as_str())
    }
}

impl Panel {
    fn show_moment(
        &mut self,
        action: RowAction,
        unit: Unit,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.detail_id() != Some(action.id) {
            return Err("记录或来源已变化，请重新选择");
        }
        let item = self.text_row(action, w, cx)?;
        let policy = prefs::ClipboardPolicy::load()?;
        task_transfer::permitted(item, &policy)?;
        let text = self
            .sheet
            .moment_text()
            .ok_or("请在文字加载完成后重新选择")?;
        if text.len() > 96 {
            return Err(Problem::Syntax.label());
        }
        let moment = Moment {
            id: item.id,
            recorded: item.recorded,
            source: item.source.clone(),
            input: text.to_owned(),
            range: self.sheet.range(),
            policy,
            unit,
            result: time::convert(text, unit),
        };
        self.invalidate_intent();
        if self.nav.focused(w) == Some(Stop::Moment) {
            let next = match &moment.result {
                Ok(_) => Stop::MomentCopy,
                Err(Problem::Choice) => Stop::UnixSeconds,
                Err(_) => Stop::MomentClose,
            };
            w.focus(self.nav.handle(next), cx);
        }
        self.sheet.moment = Some(moment);
        Ok(())
    }

    pub(super) fn close_moment(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.invalidate_intent();
        self.sheet.moment = None;
        if matches!(
            self.nav.focused(w),
            Some(Stop::UnixSeconds | Stop::UnixMillis | Stop::MomentCopy | Stop::MomentClose)
        ) {
            w.focus(self.nav.handle(Stop::Moment), cx);
        }
        cx.notify();
    }

    pub(in crate::clipboard) fn current_moment(&self, action: CopyAction) -> Option<&str> {
        if self.detail_id() != Some(action.row.id)
            || action.recognized.is_some()
            || !action.row.valid(self.selected, self.intent)
        {
            return None;
        }
        let item = self.history.get(action.row.id)?;
        self.sheet
            .moment_result(item, &prefs::ClipboardPolicy::load().ok()?)
    }

    pub(super) fn moment_view(&self, item: &Item, cx: &mut Context<Self>) -> Option<Div> {
        if item.kind() != Category::Text || self.sheet.moment_text().is_none() {
            return None;
        }
        let action = self.copy_action(false)?;
        let p = self.nav.palette;
        let view = self.sheet.moment_for(item);
        let choice = |key, label, unit| {
            let stop = match unit {
                Unit::Date => Stop::Moment,
                Unit::Seconds => Stop::UnixSeconds,
                Unit::Millis => Stop::UnixMillis,
            };
            self.nav
                .button(
                    stop,
                    action.row.key(key),
                    label,
                    view.is_some_and(|v| v.unit == unit),
                )
                .h(px(24.))
                .flex_none()
                .on_click(cx.listener(move |this, _, w, cx| {
                    if let Err(reason) = this.show_moment(action.row, unit, w, cx) {
                        this.status = reason;
                    }
                    cx.notify();
                }))
        };
        let mut row = div()
            .flex()
            .flex_wrap()
            .flex_none()
            .items_center()
            .gap(px(5.))
            .px(px(14.))
            .py(px(5.))
            .text_size(px(12.))
            .text_color(p.muted);
        let Some(view) = view else {
            return Some(row.child(choice(
                "moment",
                pick("换成本地时间", "Convert to local time", "換成本地時間"),
                Unit::Date,
            )));
        };
        if view.unit != Unit::Date || view.result == Err(Problem::Choice) {
            row = row
                .child(choice(
                    "unix-sec",
                    pick("Unix 秒", "Unix seconds", "Unix 秒"),
                    Unit::Seconds,
                ))
                .child(choice(
                    "unix-ms",
                    pick("Unix 毫秒", "Unix milliseconds", "Unix 毫秒"),
                    Unit::Millis,
                ));
        }
        match &view.result {
            Ok(value) => {
                let days = value.day_delta;
                let delta = if days == 0 {
                    pick("同日", "same day", "同日").to_owned()
                } else {
                    tr_format!("{days:+} 天", "{days:+} day(s)", "{days:+} 天")
                };
                row = row.child(div().text_color(p.text).child(format!(
                    "{} → {} · {delta}",
                    view.input.trim(),
                    value.local
                )));
                let copy = self
                    .nav
                    .button(
                        Stop::MomentCopy,
                        action.row.key("copy-moment"),
                        pick("复制结果", "Copy result", "複製結果"),
                        true,
                    )
                    .h(px(24.))
                    .flex_none()
                    .aria_label(pick(
                        "复制结果，按住 Shift 标记跳过历史",
                        "Copy result. Shift to skip history",
                        "複製結果，按住 Shift 標記跳過歷史",
                    ))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &gpui::MouseDownEvent, w, cx| {
                            this.arm_copy(action, CopyMode::Moment(e.modifiers.shift), w, cx)
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, _| {
                            if this.pending_copy.as_ref().is_some_and(|p| {
                                p.action == action && matches!(p.mode, CopyMode::Moment(_))
                            }) {
                                this.pending_copy = None;
                            }
                        }),
                    )
                    .on_click(cx.listener(move |this, event, w, cx| match event {
                        gpui::ClickEvent::Mouse(mouse) => this.release_copy(
                            action,
                            CopyMode::Moment(mouse.up.modifiers.shift),
                            w,
                            cx,
                        ),
                        _ => this.copy_now(action, CopyMode::Moment(false), w, cx),
                    }));
                row = row.child(copy);
            }
            Err(problem) => row = row.child(problem.label()),
        }
        Some(
            row.child(
                self.nav
                    .button(
                        Stop::MomentClose,
                        action.row.key("close-moment"),
                        pick("收起", "Close", "收起"),
                        false,
                    )
                    .h(px(24.))
                    .flex_none()
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if action.row.valid(this.selected, this.intent) {
                            this.close_moment(w, cx);
                        }
                    })),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_is_bound_to_an_explicit_slice_source_and_policy() {
        let policy = prefs::ClipboardPolicy {
            options: prefs::TEXT,
            limits: Default::default(),
            storage: Default::default(),
            excluded: Vec::new(),
        };
        let mut item = Item::new(Content::Text("Only 1234 selected".into())).unwrap();
        item.id = 71;
        item.source = Some("allowed.exe".into());
        let mut sheet = Sheet {
            text: "Only 1234 selected".into(),
            ..Default::default()
        };
        assert!(sheet.moment_text().is_none());
        sheet.anchor = 9;
        sheet.caret = 5;
        assert_eq!(sheet.moment_text(), Some("1234"));
        sheet.moment = Some(Moment {
            id: item.id,
            source: item.source.clone(),
            recorded: item.recorded,
            policy: policy.clone(),
            range: 5..9,
            input: "1234".into(),
            unit: Unit::Millis,
            result: Err(Problem::Choice),
        });
        assert!(sheet.moment_result(&item, &policy).is_none());
        sheet.moment.as_mut().unwrap().result = Ok(Value {
            local: "synthetic local time".to_owned(),
            day_delta: 0,
        });
        assert_eq!(
            sheet.moment_result(&item, &policy),
            Some("synthetic local time")
        );
        let mut excluded = policy.clone();
        excluded.excluded.push("allowed.exe".into());
        assert!(sheet.moment_result(&item, &excluded).is_none());
        item.id += 1;
        assert!(sheet.moment_result(&item, &policy).is_none());
        item.id -= 1;
        item.source = Some("other.exe".into());
        assert!(sheet.moment_result(&item, &policy).is_none());
        item.source = Some("allowed.exe".into());
        sheet.caret = 6;
        assert!(sheet.moment_result(&item, &policy).is_none());
        sheet.caret = 5;
        sheet.text = "Only 4321 selected".into();
        assert!(sheet.moment_result(&item, &policy).is_none());
        sheet.text = "Only 1234 selected".into();
        sheet.ocr = Some(true);
        assert!(sheet.moment_result(&item, &policy).is_none());
        for private in [true, false] {
            assert!(!CopyMode::Moment(private).should_minimize(Ok(()), || panic!()));
        }
    }
}
