//! Plain drafts stay in memory. Time and tag recognition is always shown
//! before save and dismissing it preserves the exact typed title.
use super::*;
use session::Then;

#[derive(Default, PartialEq)]
struct Values {
    text: [String; 4],
    due: Deadline,
    alarm_unit: u32,
    smart: model::SmartList,
    all_lists: bool,
    list: u64,
    star: bool,
    plan: bool,
    color: u8,
    repeat: Option<Repeat>,
    related: Vec<u64>,
}

/// Clearing a recognized date is an explicit decision too. Keep it distinct
/// from a draft that still follows the title's changing suggestion.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Deadline {
    #[default]
    Suggested,
    Chosen(Option<i64>),
}

impl Deadline {
    pub fn resolve(self, suggested: Option<i64>) -> Option<i64> {
        match self {
            Self::Suggested => suggested,
            Self::Chosen(value) => value,
        }
    }
}

pub(super) struct CaptureOptions(u64, bool, Deadline);

pub(super) struct Form {
    pub incoming: Option<runtime::Transfer>,
    pub title: Input,
    pub notes: Input,
    pub date: Input,
    pub due: Deadline,
    pub picker: Option<planner::Picker>,
    pub extra: Input,
    pub star: bool,
    pub plan: bool,
    pub plan_day: Option<i64>,
    pub list: u64,
    pub color: u8,
    pub repeat: Option<Repeat>,
    pub trial: repetition::Trial,
    pub related: Vec<u64>,
    pub relation_draft: Option<Vec<u64>>,
    pub preview: TitlePreview,
    pub list_picker: home::Picker,
    pub review: Option<report::Preview>,
    pub all_lists: bool,
    pub original: Option<Task>,
    pub alarm_unit: u32,
    pub alarm_parent: Option<u64>,
    pub smart: model::SmartList,
    initial: Values,
}

impl Form {
    pub fn new(w: &mut Window, cx: &mut Context<Page>) -> Self {
        Self {
            title: field("名称或任务标题", "", 1, w, cx),
            notes: field("备注", "添加补充说明（可选）", 3, w, cx),
            date: field("日期", "YYYY-MM-DD", 1, w, cx),
            due: Deadline::default(),
            picker: None,
            extra: field("标签或间隔", "", 1, w, cx),
            incoming: None,
            star: false,
            plan: false,
            plan_day: None,
            list: 0,
            color: 0,
            repeat: None,
            trial: Default::default(),
            related: Vec::new(),
            relation_draft: None,
            preview: Default::default(),
            list_picker: home::Picker::new(w, cx),
            review: None,
            all_lists: true,
            original: None,
            alarm_unit: 1,
            alarm_parent: None,
            smart: Default::default(),
            initial: Values::default(),
        }
    }
    pub fn inputs(&self) -> [&Input; 4] {
        [&self.title, &self.notes, &self.date, &self.extra]
    }
    pub fn repeat_rule(&self, cx: &App) -> Result<Option<Repeat>, String> {
        if matches!(self.repeat, Some(Repeat::After(_))) {
            let n = self
                .extra
                .read(cx)
                .query()
                .trim()
                .parse::<u16>()
                .ok()
                .filter(|v| *v > 0)
                .ok_or("请输入有效的间隔天数")?;
            Ok(Some(Repeat::After(n)))
        } else {
            Ok(self.repeat)
        }
    }
    fn values(&self, cx: &App) -> Values {
        Values {
            text: self.inputs().map(|input| input.read(cx).query().into()),
            due: self.due,
            alarm_unit: self.alarm_unit,
            smart: self.smart.clone(),
            all_lists: self.all_lists,
            list: self.list,
            star: self.star,
            plan: self.plan,
            color: self.color,
            repeat: self.repeat,
            related: self.related.clone(),
        }
    }
    pub fn changed(&self, dialog: Option<Dialog>, cx: &App) -> bool {
        matches!(
            dialog,
            Some(
                Dialog::Compose
                    | Dialog::Edit(_)
                    | Dialog::List(_)
                    | Dialog::When(_)
                    | Dialog::Advance(..)
                    | Dialog::Tags(_)
                    | Dialog::Relation(_)
                    | Dialog::Repeat(_)
                    | Dialog::Steps(_)
                    | Dialog::Smart(_)
                    | Dialog::DeleteSmart(_)
                    | Dialog::SaveFilter
                    | Dialog::Template
            )
        ) && (self.due != self.initial.due
            || self.picker.as_ref().is_some_and(planner::Picker::changed)
            || self.list != self.initial.list
            || self.smart != self.initial.smart
            || (matches!(dialog, Some(Dialog::Smart(_) | Dialog::DeleteSmart(_)))
                && self.all_lists != self.initial.all_lists)
            || self.alarm_unit != self.initial.alarm_unit
            || self.star != self.initial.star
            || self.plan != self.initial.plan
            || self.color != self.initial.color
            || self.repeat != self.initial.repeat
            || self.related != self.initial.related
            || self
                .inputs()
                .into_iter()
                .zip(&self.initial.text)
                .any(|(f, old)| {
                    let field = f.read(cx);
                    field.composing() || field.query() != old
                }))
    }
    pub fn next_capture(&self) -> CaptureOptions {
        CaptureOptions(self.list, self.plan, self.due)
    }
    pub fn restore_capture(&mut self, opts: CaptureOptions, cx: &App) {
        self.list = opts.0;
        self.plan = opts.1;
        self.due = opts.2;
        self.initial = self.values(cx);
    }
}

pub(super) fn parse_tags(text: &str) -> Vec<String> {
    let mut tags = vec![];
    for tag in text
        .split(|c: char| c.is_whitespace() || matches!(c, '#' | ',' | '，' | '、'))
        .filter(|s| !s.is_empty())
    {
        if !tags.iter().any(|s| s == tag) {
            tags.push(tag.to_owned());
        }
    }
    tags
}

pub(super) fn tags_text(task: &Task) -> String {
    task.tags
        .iter()
        .map(|t| format!("#{t}"))
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn short_due(t: i64) -> String {
    if t.rem_euclid(1440) == 1439 {
        format_day(day(t))
    } else {
        format_time(t)
    }
}

pub(super) fn needs_review(raw: &str) -> bool {
    let text = raw.trim();
    text.contains(['\n', '\r']) || text.chars().nth(model::TITLE_LIMIT).is_some()
}

/// Relative dates are fixed when the user last changed the text. The time of
/// the last list refresh can be hours earlier, or roll forward before Save.
#[derive(Default)]
pub(super) struct TitlePreview {
    raw: String,
    task: Option<Task>,
}

impl TitlePreview {
    pub fn update(&mut self, text: &str, at: i64) {
        if text == self.raw {
            return;
        }
        if needs_review(text) || text.trim().is_empty() {
            *self = Self::default();
            return;
        }
        self.raw = text.to_owned();
        self.task = model::recognize(text, at);
    }

    pub fn current(&self, raw: &str) -> Option<&Task> {
        self.task.as_ref().filter(|_| self.raw == raw)
    }

    pub fn dismiss(&mut self) {
        self.task = None;
    }
}

pub(super) fn suggestion_label(task: &Task, at: i64) -> String {
    let mut parts = Vec::new();
    if let Some(due) = task.due {
        parts.push(platform_win::tr_format!(
            "截止 {}",
            "Due {}",
            "截止 {}",
            time_label(due, at)
        ));
    }
    if !task.tags.is_empty() {
        parts.push(tags_text(task));
    }
    if let Some(t) = task.remind {
        parts.push(platform_win::tr_format!(
            "提醒 {}",
            "Remind {}",
            "提醒 {}",
            model::minute_label(t, at)
        ));
    }
    parts.join("  ·  ")
}

impl Page {
    pub(super) fn open_dialog(&mut self, dialog: Dialog, w: &mut Window, cx: &mut Context<Self>) {
        if self.saving
            || self.discard.is_some()
            || self.editor.is_some()
            || self.source_preview.is_some()
        {
            return;
        }
        self.standalone_success = false;
        self.menu = None;
        self.dialog = Some(dialog);
        self.error = None;
        let f = &mut self.form;
        f.star = false;
        f.due = Deadline::default();
        f.picker = None;
        f.plan_day = None;
        f.plan = !self.agenda.open && self.view == View::Today;
        f.list = self.filter.list.unwrap_or_default();
        f.color = (self.board.lists.len() % 6) as u8;
        f.preview = Default::default();
        f.list_picker.close();
        f.related.clear();
        f.relation_draft = None;
        f.repeat = None;
        f.trial = Default::default();
        f.original = None;
        f.alarm_unit = 1;
        f.alarm_parent = None;
        f.smart = Default::default();
        let smart = matches!(dialog, Dialog::Smart(_));
        f.date.update(cx, |field, _| {
            if dialog == Dialog::Compose {
                // The composer uses a calendar for due dates. Its spare text
                // input can search prerequisites without touching the title.
                field.describe("搜索其他任务", "")
            } else if smart {
                field.describe("关键词", "标题、备注或标签")
            } else {
                field.describe("日期", "YYYY-MM-DD")
            }
        });
        f.extra.update(cx, |field, _| {
            if smart {
                field.describe("标签", "完整标签名")
            } else if matches!(dialog, Dialog::Compose | Dialog::Edit(_) | Dialog::Tags(_)) {
                field.describe("标签", "输入标签，用空格或逗号分隔")
            } else if matches!(dialog, Dialog::Advance(..)) {
                field.describe("提前时间", "")
            } else {
                field.describe("标签或间隔", "")
            }
        });
        let mut values = std::array::from_fn::<_, 4, _>(|_| String::new());
        let mut focus = Some(0);
        match dialog {
            Dialog::Compose if self.agenda.open => {
                f.plan_day = self.agenda.default_plan();
                f.plan = f.plan_day.is_some();
                if let Some(t) = self.agenda.default_due() {
                    f.due = Deadline::Chosen(Some(t));
                }
            }
            Dialog::Compose => {}
            Dialog::List(id) => {
                if let Some(list) = self.board.lists.iter().find(|l| l.id == id) {
                    values[0] = list.name.clone();
                    f.color = list.color;
                }
            }
            Dialog::Smart(id) => {
                f.smart = self
                    .board
                    .smart_lists
                    .iter()
                    .find(|l| l.id == id)
                    .cloned()
                    .unwrap_or_default();
                if id == 0 {
                    f.smart = smart::from_filter(&self.filter);
                }
                f.list = f.smart.list.unwrap_or_default();
                f.all_lists = f.smart.list.is_none();
                values[0] = f.smart.name.clone();
                values[2] = f.smart.query.clone();
                values[3] = f.smart.tag.clone();
            }
            Dialog::SaveFilter | Dialog::Template => {}
            Dialog::Edit(id)
            | Dialog::Tags(id)
            | Dialog::Steps(id)
            | Dialog::Relation(id)
            | Dialog::Repeat(id) => {
                if let Some(task) = self.board.get(id) {
                    f.original = Some(task.clone());
                    match dialog {
                        Dialog::Edit(_) => {
                            values[0] = task.title.clone();
                            values[1] = task.notes.clone();
                            f.due = Deadline::Chosen(task.due);
                            values[3] = tags_text(task);
                            f.list = task.list;
                            f.plan = task.plan == Some(day(self.at));
                            f.star = task.star;
                        }
                        Dialog::Tags(_) => values[0] = tags_text(task),
                        Dialog::Relation(_) => f.related = task.deps.clone(),
                        Dialog::Repeat(_) => {
                            f.repeat = task.repeat;
                            f.trial.reset(now());
                            values[3] = if let Some(Repeat::After(n)) = task.repeat {
                                n.to_string()
                            } else {
                                "1".into()
                            };
                            focus = None;
                        }
                        _ => {}
                    }
                }
            }
            Dialog::Alarms(id) => {
                f.original = self.board.get(id).cloned();
                focus = None;
            }
            Dialog::Advance(id, index) => {
                f.original = self.board.get(id).cloned();
                let minutes = index
                    .and_then(|i| f.original.as_ref()?.alarms.get(i))
                    .and_then(|a| match a.when {
                        model::AlarmTime::BeforeDue(n) => Some(n),
                        _ => None,
                    })
                    .unwrap_or(15);
                let (m, unit) = alarms::duration_parts(minutes);
                f.alarm_unit = unit;
                values[3] = m.to_string();
                focus = Some(3);
            }
            Dialog::When(slot) => {
                let existing = match slot {
                    DateSlot::Plan(id)
                    | DateSlot::Start(id)
                    | DateSlot::Due(id)
                    | DateSlot::Reminder(id)
                    | DateSlot::Extra(id, _) => {
                        f.original = self.board.get(id).cloned();
                        f.original.as_ref().and_then(|t| match slot {
                            DateSlot::Plan(_) => t.plan.map(|d| d * 1440),
                            DateSlot::Start(_) => t.start,
                            DateSlot::Due(_) => t.due,
                            DateSlot::Extra(_, i) => i
                                .and_then(|i| t.alarms.get(i))
                                .and_then(|a| a.when.scheduled(t.due)),
                            _ => t.remind,
                        })
                    }
                    DateSlot::Batch => None,
                };
                f.picker = Some(planner::Picker::for_slot(
                    slot,
                    existing,
                    w,
                    &self.dialog_first,
                    &self.dialog_last,
                ));
                focus = None;
            }
            Dialog::Review => {
                f.all_lists = self.filter.list.is_none();
                f.review = None;
                values[2] = format_day(day(self.at) - 6);
                values[0] = format_day(day(self.at));
                focus = None;
            }
            _ => focus = None,
        }
        f.title.update(cx, |field, _| {
            field.preserve_pasted_lines(dialog == Dialog::Compose)
        });
        for (field, value) in f.inputs().into_iter().zip(values) {
            input::sync_text(field, &value, w, cx);
        }
        f.initial = f.values(cx);
        if let Some(i) = focus {
            f.inputs()[i].update(cx, |input, cx| input.focus_and_select_all(w, cx));
        } else {
            w.focus(&self.dialog_first, cx);
        }
        self.mark(cx);
        cx.notify();
    }

    fn finish_relations(&mut self, apply: bool, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(links) = self.form.relation_draft.take() else {
            return false;
        };
        if apply {
            self.form.related = links;
        }
        input::sync_text(&self.form.date, "", w, cx);
        w.focus(&self.form.title.focus_handle(cx), cx);
        self.mark(cx);
        cx.notify();
        true
    }

    pub(super) fn cancel_dialog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(Dialog::DeleteSmart(id)) = self.dialog
            && !self.saving
        {
            self.dialog = Some(Dialog::Smart(id));
            self.error = None;
            w.focus(&self.dialog_first, cx);
            cx.notify();
            return;
        }
        if self.saving {
            return;
        }
        if self.finish_relations(false, w, cx) {
            return;
        }
        if self.form.list_picker.is_open() {
            self.form.list_picker.close();
            cx.notify();
            return;
        }
        if let Some(id) = self.form.alarm_parent.take() {
            self.open_dialog(Dialog::Alarms(id), w, cx);
            return;
        }
        if matches!(self.surface, Surface::Quick(_)) {
            self.close_tool(w);
            return;
        }
        self.dialog = None;
        self.form.picker = None;
        self.form.review = None;
        self.menu = None;
        self.error = None;
        self.mark(cx);
        self.show_request(w, cx);
        if !self.modal() {
            w.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn parse_title(&self, raw: &str, preview: &TitlePreview) -> Task {
        let mut task = preview.current(raw).cloned().unwrap_or_else(|| Task {
            title: raw.trim().into(),
            ..Task::default()
        });
        task.list = self.filter.list.unwrap_or_default();
        if self.view == View::Today {
            task.plan = Some(day(now()));
        }
        task
    }

    pub(super) fn submit_inline(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let field = self.inline.read(cx);
        if field.composing() {
            return;
        }
        if needs_review(field.query()) {
            self.review_input(field.query().to_owned(), Then::Inline, w, cx);
            return;
        }
        let task = self.parse_title(field.query(), &self.inline_preview);
        if task.title.trim().is_empty() {
            self.fail("请填写任务标题", cx);
            return;
        }
        self.save(Change::Create(task), Then::Inline, w, cx);
    }

    pub(super) fn form_task(&self, id: u64) -> Result<Task, String> {
        let current = action::item(&self.board, id)?;
        if let Some(orig) = &self.form.original
            && orig.id == id
            && !orig.same_content(current)
        {
            return Err("这项任务已在别处修改。请保留需要的文字，取消后重新打开核对。".into());
        }
        Ok(current.clone())
    }

    fn form_action(&self, dialog: Dialog, more: bool, cx: &App) -> Result<(Change, Then), String> {
        let f = &self.form;
        let raw = f.title.read(cx).query();
        let title = raw.trim().to_owned();
        let mut then = f
            .alarm_parent
            .map_or(Then::Stay, |id| Then::Reopen(Dialog::Alarms(id)));
        let change = match dialog {
            Dialog::Compose | Dialog::Edit(_) => {
                let editing = matches!(dialog, Dialog::Edit(_));
                let mut task = if let Dialog::Edit(id) = dialog {
                    let mut t = self.form_task(id)?;
                    t.title = title;
                    t
                } else {
                    self.parse_title(raw, &f.preview)
                };
                if task.title.trim().is_empty() {
                    return Err("请填写任务标题".into());
                }
                task.notes = f.notes.read(cx).query().trim().to_owned();
                task.list = f.list;
                task.due = f.due.resolve(task.due);
                if !editing || f.plan != f.initial.plan {
                    task.plan = f.plan.then(|| f.plan_day.unwrap_or_else(|| day(now())));
                }
                task.star = f.star;
                let tags = parse_tags(f.extra.read(cx).query());
                if editing {
                    task.tags = tags;
                    Change::Edit(task)
                } else {
                    // Keep recognized trailing #tags as well as manually entered ones.
                    for tag in tags {
                        if !task.tags.contains(&tag) {
                            task.tags.push(tag);
                        }
                    }
                    task.deps = f.related.clone();
                    then = Then::Compose(more);
                    Change::Create(task)
                }
            }
            Dialog::List(id) => Change::List(id, title, f.color),
            Dialog::DeleteList(id) => Change::RemoveList(id),
            Dialog::Trash(id) => Change::Trash(id, true),
            Dialog::Erase(id) => Change::Erase(id),
            Dialog::Advance(id, index) => {
                let mut task = self.form_task(id)?;
                alarms::update(
                    &mut task,
                    index,
                    model::AlarmTime::BeforeDue(alarms::offset(f, cx)?),
                )?;
                Change::Edit(task)
            }
            Dialog::When(slot) => {
                let value = f.picker.as_ref().ok_or("请选择日期")?.value;
                let id = match slot {
                    DateSlot::Plan(id)
                    | DateSlot::Start(id)
                    | DateSlot::Due(id)
                    | DateSlot::Reminder(id)
                    | DateSlot::Extra(id, _) => id,
                    DateSlot::Batch => return Err("请先确认批量改期范围".into()),
                };
                let mut task = self.form_task(id)?;
                match slot {
                    DateSlot::Plan(_) => task.plan = value.map(day),
                    DateSlot::Start(_) => task.start = value,
                    DateSlot::Due(_) => task.due = value,
                    DateSlot::Reminder(_) => task.set_reminder(value),
                    DateSlot::Extra(_, Some(i)) if value.is_none() => {
                        if i >= task.alarms.len() {
                            return Err("提醒已更改，请重新打开。".into());
                        }
                        task.alarms.remove(i);
                    }
                    DateSlot::Extra(_, index) => {
                        let m = value.ok_or("请选择提醒日期和时间。")?;
                        alarms::update(&mut task, index, model::AlarmTime::Fixed(m))?;
                    }
                    _ => unreachable!(),
                }
                Change::Edit(task)
            }
            Dialog::Tags(id) => {
                let mut task = self.form_task(id)?;
                task.tags = parse_tags(&title);
                Change::Edit(task)
            }
            Dialog::Relation(id) => {
                let mut task = self.form_task(id)?;
                task.deps = f.related.clone();
                Change::Edit(task)
            }
            Dialog::Repeat(id) => {
                self.form_task(id)?;
                Change::Repeat(id, f.repeat_rule(cx)?)
            }
            Dialog::Steps(id) => {
                if title.is_empty() {
                    return Err("请填写子步骤".into());
                }
                let mut task = self.form_task(id)?;
                task.steps.push(model::Step { title, done: false });
                then = Then::Reopen(dialog);
                Change::Edit(task)
            }
            Dialog::ConfirmBatch(op) => Change::Batch(self.chosen(), op),
            Dialog::Smart(id) | Dialog::DeleteSmart(id) => {
                if id != 0
                    && self.board.smart_lists.iter().find(|l| l.id == id) != Some(&f.initial.smart)
                {
                    return Err("智能清单已更改，请重新打开。".into());
                }
                if matches!(dialog, Dialog::DeleteSmart(_)) {
                    Change::RemoveSmart(id)
                } else {
                    Change::Smart(model::SmartList {
                        id,
                        name: title,
                        list: (!f.all_lists).then_some(f.list),
                        tag: f.extra.read(cx).query().into(),
                        query: f.date.read(cx).query().into(),
                        ..f.smart.clone()
                    })
                }
            }
            Dialog::SaveFilter => Change::Filter(Filter {
                name: title,
                ..self.filter.clone()
            }),
            Dialog::Template => Change::Template(title, self.chosen()),
            _ => return Err("请选择要执行的操作".into()),
        };
        Ok((change, then))
    }

    pub(super) fn chosen(&self) -> Vec<u64> {
        if self.multi {
            self.rows
                .ids
                .iter()
                .copied()
                .filter(|id| self.checked.contains(id))
                .collect()
        } else {
            self.selected.into_iter().collect()
        }
    }

    pub(super) fn submit(&mut self, more: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.dialog else {
            return;
        };
        if self.form.inputs().iter().any(|f| f.read(cx).composing()) {
            return;
        }
        if self.finish_relations(true, w, cx) {
            return;
        }
        if dialog == Dialog::Compose && needs_review(self.form.title.read(cx).query()) {
            self.review_input(
                self.form.title.read(cx).query().to_owned(),
                Then::Compose(more),
                w,
                cx,
            );
            return;
        }
        if dialog == Dialog::When(DateSlot::Batch) {
            if let Some(picker) = &self.form.picker {
                self.open_dialog(Dialog::ConfirmBatch(Bulk::Due(picker.value)), w, cx);
            }
            return;
        }
        if matches!(
            dialog,
            Dialog::Alerts | Dialog::Templates | Dialog::Review | Dialog::Batch
        ) {
            return;
        }
        match self.form_action(dialog, more, cx) {
            Ok((action, then)) => self.save(action, then, w, cx),
            Err(e) => self.fail(e, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn review_multiline_or_overlong_input_without_parsing_it_as_a_title() {
        assert!(!needs_review("单行文字\r\n"));
        assert!(!needs_review(&"字".repeat(model::TITLE_LIMIT)));
        assert!(needs_review(&"字".repeat(model::TITLE_LIMIT + 1)));
        assert!(needs_review("第一条\r\n第二条"));
        let mut preview = TitlePreview::default();
        preview.update("明天下午三点交稿\n第二条", 0);
        assert!(preview.task.is_none());
    }
    #[test]
    fn plain_title_opt_out_is_local_to_the_exact_text() {
        let title = "明天下午三点交稿 #工作";
        let mut preview = TitlePreview::default();
        preview.update(title, 1000);
        let draft = preview.current(title).unwrap();
        assert_eq!(draft.title, "交稿");
        assert_eq!(draft.due, Some(1440 + 15 * 60));
        assert_eq!(draft.tags, vec!["工作"]);
        preview.dismiss();
        preview.update(title, 1002);
        assert!(preview.current(title).is_none());
        preview.update("明天下午三点交稿", 1003);
        assert!(preview.current("明天下午三点交稿").is_some());
    }
    #[test]
    fn relative_reminders_use_typed_minute_and_save_the_visible_suggestion() {
        let mut preview = TitlePreview::default();
        let title = "10分钟后提醒我喝水";
        preview.update("昨天的草稿", 100);
        preview.update(title, 760);
        assert_eq!(preview.current(title).unwrap().remind, Some(770));
        preview.update(title, 763);
        assert_eq!(preview.current(title).unwrap().remind, Some(770));
        assert!(preview.current("刚改的内容").is_none());
    }
    #[test]
    fn tags_and_date_only_deadlines_round_trip() {
        assert_eq!(
            parse_tags("#工作，#生活 工作 、紧急"),
            ["工作", "生活", "紧急"]
        );
        assert_eq!(short_due(1439), "1970-01-01");
        assert_eq!(short_due(0), "1970-01-01 00:00");
    }
}
