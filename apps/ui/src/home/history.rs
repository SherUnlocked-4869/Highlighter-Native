use platform_win::locale::tr;
use super::*;
use gpui::{Pixels, relative};
use std::cell::Cell;

const DELAYS: [&str; 3] = ["立即", "1 分钟", "5 分钟"];
const BUDGETS: [(&str, &str, i32, i32); 3] = [
    ("原件容量上限（MiB）", "64–1024", 64, 1024),
    ("磁盘软上限（MiB）", "128–2048", 128, 2048),
    ("缩略图容量上限（MiB）", "16–256", 16, 256),
];
pub(super) struct Controls {
    limit: Entity<input::TextInput>,
    days: Entity<input::TextInput>,
    budgets: [Entity<input::TextInput>; 3],
    release: usize,
    excluded: Entity<input::TextInput>,
    counts: Option<(usize, usize)>,
    stats: Option<clipboard::Capacity>,
    saved_storage: ClipboardStorage,
    saved_limit: usize,
    pending: Option<(clipboard::ReplyWindow, gpui::Task<()>)>,
    rail: Rc<Cell<Bounds<Pixels>>>,
    dragging: bool,
}
impl Controls {
    pub(super) fn input_for(&self, name: &str) -> Option<&Entity<input::TextInput>> {
        match name {
            "普通记录数量上限" => Some(&self.limit),
            "普通记录保留天数" => Some(&self.days),
            "排除应用" => Some(&self.excluded),
            _ => BUDGETS
                .iter()
                .position(|(title, ..)| title.strip_suffix("（MiB）") == Some(name))
                .map(|i| &self.budgets[i]),
        }
    }
    pub(super) fn new(w: &mut Window, cx: &mut Context<Home>) -> Option<Box<Self>> {
        let policy = ClipboardPolicy::load().ok()?;
        let limits = policy.limits;
        let storage = policy.storage;
        let sizes = [
            storage.payload_mib,
            storage.disk_mib,
            storage.thumbnails_mib,
        ];
        let budgets = std::array::from_fn(|i| {
            let (label, range, ..) = BUDGETS[i];
            input::field(cx, w, label, range, 4 + i as isize, sizes[i].to_string())
        });
        let names = policy.excluded.join("\n");
        let excluded = input::field(cx, w, "排除应用", "", 7, names);
        excluded.update(cx, |editor, _| editor.multiline(4));
        let limit = input::field(
            cx,
            w,
            "普通记录数量上限",
            "100–5000",
            2,
            limits.ordinary.to_string(),
        );
        let days = input::field(
            cx,
            w,
            "普通记录保留天数",
            "1–365",
            3,
            limits.days.to_string(),
        );
        for field in [&limit, &days, &excluded].into_iter().chain(&budgets) {
            field.update(cx, |input, _| input.compact = true);
            cx.observe(field, |home, _, cx| {
                home.message = None;
                cx.notify();
            })
            .detach();
        }
        Some(Box::new(Self {
            limit,
            days,
            budgets,
            release: ClipboardStorage::DELAYS
                .iter()
                .position(|&ms| ms == storage.release_ms)
                .unwrap_or(0),
            excluded,
            counts: None,
            stats: None,
            saved_storage: storage,
            saved_limit: limits.ordinary,
            pending: None,
            rail: Rc::default(),
            dragging: false,
        }))
    }
    fn policy(&self, options: u32, cx: &App) -> Result<ClipboardPolicy, &'static str> {
        let field = self.excluded.read(cx);
        if field.composing()
            || self.limit.read(cx).composing()
            || self.days.read(cx).composing()
            || self.budgets.iter().any(|b| b.read(cx).composing())
        {
            return Err("请先完成输入");
        }
        let sizes = self
            .budgets
            .each_ref()
            .map(|b| b.read(cx).query().trim().parse().unwrap_or(0));
        let storage = ClipboardStorage {
            payload_mib: sizes[0],
            disk_mib: sizes[1],
            thumbnails_mib: sizes[2],
            release_ms: ClipboardStorage::DELAYS[self.release],
        }
        .validate()?;
        Ok(ClipboardPolicy {
            options,
            limits: self.limits(cx)?,
            storage,
            excluded: ClipboardPolicy::exclusions(field.query())?,
        })
    }
    fn limits(&self, cx: &App) -> Result<ClipboardLimits, &'static str> {
        let ordinary = self
            .limit
            .read(cx)
            .query()
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|n| (100..=5000).contains(n))
            .ok_or("普通记录数量上限应为 100 到 5000 之间的整数")?;
        let days = self
            .days
            .read(cx)
            .query()
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|n| (1..=365).contains(n))
            .ok_or("普通记录保留天数应为 1 到 365 之间的整数")?;
        Ok(ClipboardLimits { ordinary, days })
    }
}

fn card() -> Div {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .px(px(18.))
        .py(px(6.))
        .rounded(general::radius())
        .bg(rgb(0xffffff))
        .border_1()
        .border_color(rgb(0xe0e6ee))
}

fn form_row() -> Div {
    div()
        .flex()
        .items_center()
        .flex_none()
        .min_h(px(if general::compact() { 44. } else { 56. }))
        .gap(px(14.))
        .py(px(6.))
        .text_size(px(14.))
        .border_b_1()
        .border_color(rgb(0xe0e6ee))
}

fn field_label(name: &'static str, field: &Entity<input::TextInput>) -> Stateful<Div> {
    let field = field.clone();
    div()
        .id(name)
        .flex_1()
        .min_w_0()
        .child(tr(name))
        .on_click(move |_, w, cx| {
            field.update(cx, |input, cx| input.focus_and_select_all(w, cx));
        })
}

fn numeric(name: &'static str, min: i32, max: i32, field: &Entity<input::TextInput>) -> Div {
    let value = field.clone();
    form_row().child(field_label(name, field)).child(
        div()
            .w(relative(0.45))
            .max_w(px(220.))
            .min_w_0()
            .border_1()
            .rounded_md()
            .border_color(rgb(0xd7e1ec))
            .overflow_hidden()
            .capture_key_down(move |event: &gpui::KeyDownEvent, w, cx| {
                let step = match event.keystroke.key.as_str() {
                    "up" => 1,
                    "down" => -1,
                    _ => return,
                };
                if value.read(cx).composing() {
                    return;
                }
                value.update(cx, |input, cx| {
                    let n = input.query().trim().parse::<i32>().unwrap_or(min - step);
                    let next = n.saturating_add(step).clamp(min, max).to_string();
                    input.replace_all(&next, w, cx);
                });
                cx.stop_propagation();
            })
            .child(field.clone()),
    )
}

pub(super) struct Counts {
    policy: Option<ClipboardPolicy>,
    stats: Option<clipboard::Capacity>,
}

impl Counts {
    pub(super) fn read(owner: usize, states: usize) -> Self {
        let policy = ClipboardPolicy::load().ok();
        let enabled = policy.as_ref().map_or((states >> 16) as u32, |p| p.options) & ENABLED != 0;
        let stats = if enabled {
            clipboard::read_capacity(Home::request_from(owner as HWND, CLIP_MANAGER) as HWND)
        } else {
            None
        };
        Self { policy, stats }
    }

    pub(super) fn apply(self, home: &mut Home) {
        let Some(clips) = &mut home.clips else { return };
        if let Some(policy) = self.policy {
            clips.saved_storage = policy.storage;
            clips.saved_limit = policy.limits.ordinary;
        }
        clips.stats = self.stats;
        clips.counts = self.stats.map(|stats| (stats.ordinary, stats.pinned));
    }
}

impl Home {
    fn clear_records(&mut self, all: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(clips) = &mut self.clips else { return };
        if clips.pending.is_some() {
            return;
        }
        let Some(owner) = handle(w) else { return };
        let panel = Self::request(w, CLIP_MANAGER) as HWND;
        if panel.is_null() || self.states & ((ENABLED as usize) << 16) == 0 {
            self.message = Some("请先启用剪贴板历史并保存设置");
            cx.notify();
            return;
        }
        let (tx, rx) = async_channel::bounded(1);
        let reply = match clipboard::request_clear(panel, owner, all, tx) {
            Ok(reply) => reply,
            Err(reason) => {
                self.message = Some(reason);
                cx.notify();
                return;
            }
        };
        let response = cx.spawn_in(w, async move |home, cx| {
            let result = rx.recv().await;
            let _ = home.update_in(cx, |this, w, cx| {
                if let Some(clips) = &mut this.clips {
                    clips.pending.take();
                }
                this.refresh(w, cx);
                this.message = match result {
                    Ok(0) => None,
                    Ok(1) => Some(if all {
                        "已清空全部记录"
                    } else {
                        "已清空普通记录，置顶记录已保留"
                    }),
                    Ok(2) => Some("确认期间记录或操作发生变化，未清空"),
                    Ok(4) => Some("没有需要清空的记录"),
                    Ok(5) => Some("面板已清空，本地文件清理结果未确认"),
                    _ => Some("剪贴板忙或本地历史不可用，未清空"),
                };
                cx.notify();
            });
        });
        clips.pending = Some((reply, response));
        self.message = None;
        cx.notify();
    }
    fn save_clipboard(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let value = self.clipboard_draft();
        if value & ENABLED != 0 && value & FORMATS == 0 {
            self.message = Some("请至少选择一种记录类型");
            cx.notify();
            return;
        }
        let Some(clips) = &self.clips else { return };
        let next = match clips.policy(value, cx) {
            Ok(limits) => limits,
            Err(e) => {
                self.message = Some(e);
                cx.notify();
                return;
            }
        };
        let Ok(previous) = ClipboardPolicy::load() else {
            self.message = Some("剪贴板设置读取失败，已保留原有设置");
            cx.notify();
            return;
        };
        if next.limits.ordinary < previous.limits.ordinary
            || next.limits.days < previous.limits.days
            || next.storage.payload_mib < previous.storage.payload_mib
            || next.storage.disk_mib < previous.storage.disk_mib
            || next.storage.thumbnails_mib < previous.storage.thumbnails_mib
        {
            let answer = w.prompt(
                gpui::PromptLevel::Warning,
                tr("降低上限可能清理普通记录。置顶记录不会自动删除。继续保存？"),
                None,
                &[tr("保存设置"), tr("取消")],
                cx,
            );
            cx.spawn_in(w, async move |home, cx| {
                if let Ok(0) = answer.await {
                    let _ = home.update_in(cx, |this, w, cx| {
                        if let Some(clips) = &this.clips
                            && clips.policy(this.clipboard_draft(), cx).as_ref() == Ok(&next)
                        {
                            this.commit_clipboard(next, w, cx)
                        }
                    });
                }
            })
            .detach();
        } else {
            self.commit_clipboard(next, w, cx);
        }
    }
    fn commit_clipboard(&mut self, policy: ClipboardPolicy, w: &Window, cx: &mut Context<Self>) {
        if !policy.save() {
            self.message = Some("剪贴板设置未保存");
            cx.notify();
            return;
        }
        self.settings_sync.edited();
        let status = Self::request(w, CLIP_SAVE);
        if status == 0 {
            self.message = Some("设置已保存，托盘未响应，当前记录状态未确认");
        } else {
            self.states = status;
            self.draft = None;
            self.message = None;
            self.receipt.confirm("已保存剪贴板设置", cx);
            self.refresh(w, cx);
        }
        cx.notify();
    }
    fn drag_limit(&mut self, x: Pixels, w: &mut Window, cx: &mut Context<Self>) {
        let Some(clips) = &self.clips else { return };
        let rail = clips.rail.get();
        if rail.size.width <= px(0.) {
            return;
        }
        let t = ((x - rail.left()) / rail.size.width).clamp(0., 1.);
        self.set_limit(100 + (4900. * t).round() as i32, w, cx);
    }
    fn set_limit(&mut self, n: i32, w: &mut Window, cx: &mut Context<Self>) {
        let text = n.clamp(100, 5000).to_string();
        let Some(clips) = &self.clips else { return };
        clips.limit.update(cx, |field, cx| {
            if field.query() != text && !field.composing() {
                field.replace_all(&text, w, cx);
            }
        });
    }
    fn preview_limit(&self, clips: &Controls, cx: &mut Context<Self>) -> Div {
        let available = clips.counts.is_some();
        let (ordinary, pins) = clips.counts.unwrap_or_default();
        let value = clips.limit
            .read(cx)
            .query()
            .trim()
            .parse::<usize>()
            .unwrap_or(100)
            .clamp(100, 5000);
        let ratio = (value - 100) as f32 / 4900.;
        let rail = clips.rail.clone();
        let amount = ordinary.saturating_sub(value);
        let effect = if amount == 0 {
            tr("不会淘汰普通记录").to_string()
        } else {
            platform_win::tr_format!("将淘汰 {amount} 条普通记录", "{amount} unpinned items removed", "將移除 {amount} 筆普通記錄")
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                form_row()
                    .border_b(px(0.))
                    .child(
                        div()
                            .flex_1()
                            .child(tr("降低数量上限预览"))
                            .child(note("预计值，并发复制与保留天数也会影响最终数量。")),
                    )
                    .child(
                        div()
                            .id("limit-slider")
                            .flex_1()
                            .h(px(32.))
                            .flex()
                            .items_center()
                            .px(px(8.))
                            .when(!available, |d| d.opacity(0.45))
                            .when(available, |d| {
                                d.cursor_pointer()
                                    .tab_index(0)
                                    .aria_label(tr("降低数量上限预览"))
                                    .on_key_down(cx.listener(
                                        move |this, e: &gpui::KeyDownEvent, w, cx| {
                                            let n = value as i32;
                                            let next = match e.keystroke.key.as_str() {
                                                "left" | "down" => n - 1,
                                                "right" | "up" => n + 1,
                                                "home" => 100,
                                                "end" => 5000,
                                                "pageup" => n + 490,
                                                "pagedown" => n - 490,
                                                _ => return,
                                            };
                                            this.set_limit(next, w, cx);
                                            cx.stop_propagation();
                                        },
                                    ))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, e: &gpui::MouseDownEvent, w, cx| {
                                            let Some(clips) = &mut this.clips else { return };
                                            clips.dragging = true;
                                            this.drag_limit(e.position.x, w, cx);
                                        }),
                                    )
                                    .on_mouse_move(cx.listener(
                                        |this, e: &gpui::MouseMoveEvent, w, cx| {
                                            if this.clips.as_ref().is_some_and(|c| c.dragging)
                                                && e.pressed_button == Some(MouseButton::Left)
                                            {
                                                this.drag_limit(e.position.x, w, cx)
                                            }
                                        },
                                    ))
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, _| {
                                            if let Some(c) = &mut this.clips { c.dragging = false }
                                        }),
                                    )
                                    .on_mouse_up_out(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, _| {
                                            if let Some(c) = &mut this.clips { c.dragging = false }
                                        }),
                                    )
                            })
                            .child(
                                div()
                                    .relative()
                                    .w_full()
                                    .h(px(4.))
                                    .rounded_full()
                                    .bg(rgb(0xd8e4f2))
                                    .child(
                                        gpui::canvas(
                                            move |bounds, _, _| rail.set(bounds),
                                            |_, _, _, _| {},
                                        )
                                        .absolute()
                                        .size_full(),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            .left_0()
                                            .h_full()
                                            .w(relative(ratio))
                                            .rounded_full()
                                            .bg(rgb(0x155fb0)),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            .left(relative(ratio))
                                            .ml(px(-7.))
                                            .top(px(-5.))
                                            .size(px(14.))
                                            .rounded_full()
                                            .bg(rgb(0x155fb0)),
                                    ),
                            ),
                    ),
            )
            .child(note(if available {
                platform_win::tr_format!("上限 {value}，{effect}，置顶 {pins} 条保留。", "Limit {value}, {effect}, {pins} pinned items kept.", "上限 {value}，{effect}，保留 {pins} 筆置頂記錄。")
            } else {
                tr("启用剪贴板历史后可按当前记录数预览。").into()
            }))
    }
    fn management(&self, clips: &Controls, enabled: bool, cx: &mut Context<Self>) -> Div {
        let clearable = enabled && clips.pending.is_none();
        let actions = self
            .spot("打开剪贴板历史", div().flex().flex_wrap().gap(px(8.)))
            .child(
                control("open-clips", "打开剪贴板历史", false)
                    .when(!enabled, |d| d.tab_stop(false).opacity(0.5).cursor_default())
                    .when(enabled, |d| {
                        d.tab_index(0)
                            .on_click(cx.listener(|this, _, w, cx| this.send(CLIPBOARD, w, cx)))
                    }),
            )
            .child(
                control("refresh-clips", "刷新", false)
                    .tab_index(0)
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.refresh(w, cx);
                        cx.notify();
                    })),
            );
        let cleanup = div()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .border_t_1()
            .border_color(rgb(0xe0e6ee))
            .pt(px(8.))
            .child(self.spot("清空普通记录", div().p(px(2.)).rounded_md().child(
                control("clear-ordinary", "清空普通记录", false)
                    .text_color(rgb(0xb42318))
                    .border_color(rgb(0xffffff))
                    .hover(|s| s.bg(rgb(0xffedea)))
                    .when(!clearable, |d| d.tab_stop(false).opacity(0.5).cursor_default())
                    .when(clearable, |d| {
                        d.tab_index(0).on_click(
                            cx.listener(|this, _, w, cx| this.clear_records(false, w, cx)),
                        )
                    }),
            )))
            .child(self.spot("清空全部记录（含置顶）", div().p(px(2.)).rounded_md().child(
                control("clear-all", "清空全部记录（含置顶）", false)
                    .text_color(rgb(0xb42318))
                    .border_color(rgb(0xf2c6c0))
                    .hover(|s| s.bg(rgb(0xffedea)))
                    .when(!clearable, |d| d.tab_stop(false).opacity(0.5).cursor_default())
                    .when(clearable, |d| {
                        d.tab_index(0)
                            .on_click(cx.listener(|this, _, w, cx| this.clear_records(true, w, cx)))
                    }),
            )));
        card()
            .py(px(12.))
            .gap(px(8.))
            .child(note(clips.summary(enabled)))
            .child(actions)
            .child(cleanup)
    }

    pub(super) fn clipboard_page(&self, container: Div, cx: &mut Context<Self>) -> Div {
        if self.states == 0 {
            if self.settings_sync.reading() {
                return container.child(note("读取中…"));
            }
            return container
                .child(note("托盘暂时无响应"))
                .child(control("retry-host", "重试", true)
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.refresh(w, cx);
                        cx.notify();
                    })));
        }
        let Some(clips) = &self.clips else {
            return container
                .child(note("剪贴板设置读取失败，已保留原有设置"))
                .child(control("retry-clips", "重试", true)
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.clips = Controls::new(w, cx);
                        this.refresh(w, cx);
                        cx.notify();
                    })));
        };
        let mut settings = card();
        let draft = self.clipboard_draft();
        for (flag, label) in [
            (ENABLED, "启用剪贴板历史"),
            (PAUSED, "暂停记录"),
            (TEXT, "记录文本与链接"),
            (IMAGES, "记录静态图片"),
            (FILES, "记录复制的文件（仅保存路径）"),
        ] {
            let on = draft & flag != 0;
            let toggle = self
                .spot(label, form_row())
                .id(("clip-setting", flag as usize))
                .tab_index(0)
                .role(Role::Button)
                .aria_label(tr(label))
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .cursor_pointer()
                .child(div().flex_1().min_w_0().child(tr(label)))
                .focus_visible(|v| v.border_color(rgb(0x20344a)))
                .child(SwitchTrack(on))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.draft = Some(this.clipboard_draft() ^ flag);
                    this.message = None;
                    cx.notify();
                }));
            settings = settings.child(toggle);
        }
        let enabled = self.states & ((ENABLED as usize) << 16) != 0;
        let privacy = card().child(
            self.spot("排除应用", form_row().border_b(px(0.)))
                .child(field_label("排除应用", &clips.excluded)
                    .child(note("每行填写小写 .exe 文件名，例如 keepass.exe。同名程序一起排除，来源无法识别时跳过。")))
                .child(div().flex_1().min_w_0().border_1().border_color(rgb(0xd7e1ec))
                    .rounded_md().overflow_hidden().child(clips.excluded.clone())),
        );
        let limits = card()
            .child(self.spot("普通记录数量上限", numeric("普通记录数量上限", 100, 5000, &clips.limit)))
            .child(self.spot("普通记录保留天数", numeric("普通记录保留天数", 1, 365, &clips.days)))
            .children(BUDGETS.into_iter().zip(&clips.budgets)
                .map(|((name, _, min, max), field)| {
                    self.spot(name.trim_end_matches("（MiB）"), numeric(name, min, max, field))
                }))
            .child(self.spot("隐藏后释放面板", form_row().border_b(px(0.)))
                .child(div().flex_1().min_w_0().child(tr("隐藏后释放面板")))
                .child(self.picker.setting(
                    "release-clips", "隐藏后释放面板", DELAYS, clips.release, 160., true, cx,
                    |this, index, _, cx| {
                        if let Some(clips) = &mut this.clips { clips.release = index }
                        this.message = None;
                        cx.notify();
                    },
                )));
        container
            .child(note("本地加密保存文本、链接、静态图片和复制的文件路径。关闭后停止采集并保留历史。"))
            .child(title("记录内容"))
            .child(settings)
            .child(title("隐私与排除"))
            .child(note("复制的文件只记录路径，不读取文件内容。复制敏感内容前请先暂停记录，或排除相关应用。"))
            .child(privacy)
            .child(self.spot("容量与保留", div().child(title("容量与保留"))))
            .child(limits)
            .child(self.spot("保存剪贴板设置", div().flex().justify_end().child(
                control("save-clips", "保存剪贴板设置", true)
                    .on_click(cx.listener(|this, _, w, cx| this.save_clipboard(w, cx))),
            )))
            .child(title("记录状态"))
            .child(card().child(form_row().border_b(px(0.)).flex_wrap()
                .child(div().flex_1().child(tr("打开剪贴板历史"))).child(self.shortcut(CLIPBOARD, cx))))
            .child(card().gap(px(8.)).py(px(12.))
                .child(note("数据来自本机历史库的汇总统计，标有「估算」的值为近似值。"))
                .child(clips.capacity_card(enabled))
                .child(self.preview_limit(clips, cx)))
            .child(title("清理记录"))
            .child(self.management(clips, enabled, cx))
    }
}

fn mib(bytes: usize) -> String {
    format!("{:.1} MiB", bytes as f64 / 1_048_576.)
}

fn tile(label: &'static str, value: String, info: String) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(4.))
        .rounded_lg()
        .p_3()
        .bg(rgb(0xffffff))
        .border_1()
        .border_color(rgb(0xe0e6ee))
        .child(
            div()
                .text_size(px(15.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(value),
        )
        .child(note(format!("{} · {info}", tr(label))))
}

impl Controls {
    fn summary(&self, enabled: bool) -> String {
        if !enabled {
            return tr("启用后管理已保存记录。").into();
        }
        let Some(stats) = self.stats else {
            return tr("暂时无法读取状态，请刷新后重试。").into();
        };
        let state = if stats.listening {
            tr("正在记录")
        } else {
            tr("已暂停")
        };
        let size = stats
            .disk
            .map(mib)
            .unwrap_or_else(|| tr("本地文件状态未确认").into());
        platform_win::tr_format!("{state} · {} 条 · {size}", "{state} · {} items · {size}", "{state} · {} 筆 · {size}", stats.ordinary + stats.pinned)
    }

    fn capacity_card(&self, enabled: bool) -> Div {
        let Some(stats) = self.stats else {
            return div().child(note(if enabled {
                "暂时无法读取容量，请刷新状态后重试。"
            } else {
                "启用剪贴板历史后显示容量明细。"
            }));
        };
        let limits = self.saved_storage;
        let bytes = |n: usize| n << 20;
        let fraction = |n: usize, limit| format!("{:.1}%", 100. * n as f64 / bytes(limit) as f64);
        let pair = |first, second| div().flex().gap(px(8.)).child(first).child(second);
        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .flex_none()
            .child(pair(
                tile(
                    "普通记录",
                    format!("{} / {}", stats.ordinary, self.saved_limit),
                    platform_win::tr_format!("剩余 {} 条", "{} left", "剩餘 {} 筆",
                        self.saved_limit.saturating_sub(stats.ordinary)
                    ),
                ),
                tile(
                    "置顶记录",
                    stats.pinned.to_string(),
                    tr("不占普通上限，不会自动淘汰").into(),
                ),
            ))
            .child(pair(
                tile(
                    "原件占用",
                    format!("{} / {} MiB", mib(stats.payload), limits.payload_mib),
                    fraction(stats.payload, limits.payload_mib),
                ),
                tile(
                    "缩略图占用",
                    format!("{} / {} MiB", mib(stats.thumbnails), limits.thumbnails_mib),
                    fraction(stats.thumbnails, limits.thumbnails_mib),
                ),
            ))
            .child(note("原件按普通与置顶记录合计，缩略图按当前缓存像素统计。"));
        if let Some(disk) = stats.disk {
            card = card
                .child(
                    form_row()
                        .child(div().flex_1().child(tr("磁盘占用（估算）")))
                        .child(note(format!(
                            "{} / {} MiB（{}）",
                            mib(disk),
                            limits.disk_mib,
                            fraction(disk, limits.disk_mib)
                        ))),
                )
                .child(note(platform_win::tr_format!(
                    "原件剩余 {}，磁盘软上限剩余约 {}。磁盘统计包含最近一次写入的加密原件和索引。",
                    "{} for originals and about {} of the disk soft limit remain. Disk usage includes the last saved encrypted originals and index.",
                    "原件剩餘 {}，磁碟軟上限剩餘約 {}。磁碟統計包含最近一次寫入的加密原件和索引。",
                    mib(bytes(limits.payload_mib).saturating_sub(stats.payload)),
                    mib(bytes(limits.disk_mib).saturating_sub(disk))
                )));
        } else {
            card = card.child(note("无法确认本地加密历史文件的占用。"));
        }
        if stats.pinned > 0
            && (stats.skipped[6] > 0 || stats.payload >= bytes(limits.payload_mib) * 9 / 10)
        {
            card = card.child(note(
                "置顶记录可能占用容量，打开历史面板后可用「仅看置顶」筛选。",
            ));
        }
        let mut reasons = div().flex().flex_col().gap(px(3.)).flex_1().min_w_0();
        for (reason, n) in clipboard::REASONS.into_iter().zip(stats.skipped) {
            if n != 0 {
                reasons = reasons.child(note(format!("{} × {n}", tr(reason))));
            }
        }
        reasons = reasons.child(note(match stats.last {
            Some(i) => platform_win::tr_format!("最近一次为{} × {}", "Last skipped for {} × {}", "最近一次為{} × {}", tr(clipboard::REASONS[i]), stats.skipped[i]),
            None => tr("本次运行尚未跳过任何复制。").into(),
        }));
        card.child(
            form_row()
                .items_start()
                .child(
                    div()
                        .flex_1()
                        .child(tr("本次运行跳过的复制"))
                        .child(note("只统计面板监听期间的原因和次数，不显示具体内容。")),
                )
                .child(reasons),
        )
    }
}
