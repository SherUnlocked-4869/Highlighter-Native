use super::*;
use gpui::{Pixels, relative};
use std::cell::Cell;

pub(super) struct Controls {
    limit: Entity<input::TextInput>,
    days: Entity<input::TextInput>,
    excluded: Entity<input::TextInput>,
    counts: Option<(usize, usize)>,
    pending: Option<(clipboard::ReplyWindow, gpui::Task<()>)>,
    rail: Rc<Cell<Bounds<Pixels>>>,
    dragging: bool,
}
impl Controls {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Home>) -> Self {
        let policy = ClipboardPolicy::load().ok();
        let limits = policy.as_ref().map(|p| p.limits).unwrap_or_default();
        let names = policy.map(|p| p.excluded.join("\n")).unwrap_or_default();
        let excluded = input::field(cx, w, "排除应用", "", 4, names);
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
        for field in [&limit, &days, &excluded] {
            field.update(cx, |input, _| input.compact = true);
            cx.observe(field, |home, _, cx| {
                home.message = None;
                cx.notify();
            })
            .detach();
        }
        Self {
            limit,
            days,
            excluded,
            counts: None,
            pending: None,
            rail: Rc::default(),
            dragging: false,
        }
    }
    fn policy(&self, options: u32, cx: &App) -> Result<ClipboardPolicy, &'static str> {
        let field = self.excluded.read(cx);
        if field.composing() || self.limit.read(cx).composing() || self.days.read(cx).composing() {
            return Err("请先完成输入");
        }
        Ok(ClipboardPolicy {
            options,
            limits: self.limits(cx)?,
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

fn numeric(name: &'static str, range: &'static str, field: &Entity<input::TextInput>) -> Div {
    row()
        .child(div().flex_1().child(name))
        .child(note(range))
        .child(
            div()
                .w(px(108.))
                .border_1()
                .rounded_md()
                .border_color(rgb(0xd7e1ec))
                .overflow_hidden()
                .child(field.clone()),
        )
}

impl Home {
    pub(super) fn refresh_counts(&mut self, w: &Window) {
        let counts = Self::request(w, CLIP_COUNTS);
        self.clips.counts = (counts >> 32 == 1).then_some((counts & 65535, (counts >> 16) & 65535));
    }
    fn clear_records(&mut self, all: bool, w: &mut Window, cx: &mut Context<Self>) {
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
                this.clips.pending.take();
                this.refresh_counts(w);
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
        self.clips.pending = Some((reply, response));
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
        let next = match self.clips.policy(value, cx) {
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
        {
            let answer = w.prompt(
                gpui::PromptLevel::Warning,
                "降低上限可能清理普通记录。置顶记录不会自动删除。继续保存？",
                None,
                &["保存设置", "取消"],
                cx,
            );
            cx.spawn_in(w, async move |home, cx| {
                if let Ok(0) = answer.await {
                    let _ = home.update_in(cx, |this, w, cx| {
                        if this.clips.policy(this.clipboard_draft(), cx).as_ref() == Ok(&next) {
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
        let status = Self::request(w, CLIP_SAVE);
        if status == 0 {
            self.message = Some("设置已保存，托盘未响应，当前记录状态未确认");
        } else {
            self.states = status;
            self.draft = None;
            self.message = Some("已保存剪贴板设置");
            self.refresh_counts(w);
        }
        cx.notify();
    }
    fn drag_limit(&mut self, x: Pixels, w: &mut Window, cx: &mut Context<Self>) {
        let rail = self.clips.rail.get();
        if rail.size.width <= px(0.) {
            return;
        }
        let t = ((x - rail.left()) / rail.size.width).clamp(0., 1.);
        let text = (100 + (4900. * t).round() as usize).to_string();
        self.clips.limit.update(cx, |field, cx| {
            if field.query() != text && !field.composing() {
                let n = field.query().encode_utf16().count();
                field.replace_text_in_range(Some(0..n), &text, w, cx);
            }
        });
    }
    fn preview_limit(&self, cx: &mut Context<Self>) -> Div {
        let Some((ordinary, pins)) = self.clips.counts else {
            return row().child(note("启用剪贴板历史后可按当前记录数预览。"));
        };
        let value = self
            .clips
            .limit
            .read(cx)
            .query()
            .trim()
            .parse::<usize>()
            .unwrap_or(100)
            .clamp(100, 5000);
        let ratio = (value - 100) as f32 / 4900.;
        let rail = self.clips.rail.clone();
        let amount = ordinary.saturating_sub(value);
        let effect = if amount == 0 {
            "不会淘汰普通记录".to_string()
        } else {
            format!("将淘汰 {amount} 条普通记录")
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                row()
                    .child(
                        div()
                            .flex_1()
                            .child("降低数量上限预览")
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
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, e: &gpui::MouseDownEvent, w, cx| {
                                    this.clips.dragging = true;
                                    this.drag_limit(e.position.x, w, cx);
                                }),
                            )
                            .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, w, cx| {
                                if this.clips.dragging
                                    && e.pressed_button == Some(MouseButton::Left)
                                {
                                    this.drag_limit(e.position.x, w, cx)
                                }
                            }))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, _| this.clips.dragging = false),
                            )
                            .on_mouse_up_out(
                                MouseButton::Left,
                                cx.listener(|this, _, _, _| this.clips.dragging = false),
                            )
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
            .child(note(format!(
                "上限 {value}，{effect}，置顶 {pins} 条保留。"
            )))
    }
    pub(super) fn clipboard_page(&self, container: Div, cx: &mut Context<Self>) -> Div {
        let mut view = container.child(note(
            "本地加密保存文本、链接、静态图片和复制的文件路径。关闭后停止采集并保留历史。",
        ));
        for (flag, label, detail) in [
            (ENABLED, "启用剪贴板历史", "复制敏感内容前请暂停记录。"),
            (PAUSED, "暂停记录", "暂停期间保留已有记录。"),
            (TEXT, "记录文本与链接", "包括多行文本和网页地址。"),
            (IMAGES, "记录静态图片", "保存静态图片。"),
            (FILES, "记录复制的文件（仅保存路径）", "不读取文件内容。"),
        ] {
            view = view.child(self.setting(CLIP_SETTINGS | flag as usize, label, detail, 0, cx));
        }
        let summary = match self.clips.counts {
            Some((ordinary, pins)) => format!("普通记录 {ordinary} 条，置顶记录 {pins} 条"),
            None => "启用后管理已保存记录。".into(),
        };
        view.child(numeric("普通记录数量上限","100–5000",&self.clips.limit))
            .child(numeric("普通记录保留天数","1–365",&self.clips.days))
            .child(row()
                .child(div().flex_1().child("排除应用").child(note("每行填写小写 .exe 文件名，例如 keepass.exe。同名程序一起排除，来源无法识别时跳过。")))
                .child(div().flex_1().min_w_0().border_1().border_color(rgb(0xd7e1ec)).rounded_md().overflow_hidden()
                    .child(self.clips.excluded.clone())))
            .child(div().flex().justify_end().child(control("save-clips","保存设置",true)
                .on_click(cx.listener(|this,_,w,cx| this.save_clipboard(w,cx)))))
            .child(row().child(div().flex_1().child("剪贴板历史").child(note(summary)))
                .child(control("open-clips","打开历史面板",false).on_click(cx.listener(|this,_,w,cx|this.send(CLIPBOARD,w,cx))))
                .child(control("refresh-clips","刷新",false).on_click(cx.listener(|this,_,w,cx|{this.refresh_counts(w);cx.notify()}))))
            .when(self.states & ((ENABLED as usize)<<16)!=0,|v|v.child(
                div().flex().gap(px(8.)).justify_end()
                    .child(control("clear-ordinary","清空普通记录",false)
                        .on_click(cx.listener(|this,_,w,cx|this.clear_records(false,w,cx))))
                    .child(control("clear-all","清空全部记录（含置顶）",false).text_color(rgb(0xb42318))
                        .on_click(cx.listener(|this,_,w,cx|this.clear_records(true,w,cx))))))
            .child(row().child(div().flex_1().child("打开剪贴板历史")).child(self.shortcut(CLIPBOARD,cx)))
            .child(title("容量与保留"))
            .child(note("置顶记录不占普通上限，不会自动淘汰。文本与路径共用 1 MiB，图片像素数据共用 64 MiB。"))
            .child(self.preview_limit(cx))
    }
}
