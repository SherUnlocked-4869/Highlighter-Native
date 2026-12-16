use super::*;
use crate::ai::{CUSTOM_LIMIT, CustomAction, Toolbar};
use platform_win::selection::Tool;
use prompts::THINKING;

pub(super) struct Editor {
    id: String,
    name: Entity<input::TextInput>,
    prompt: Entity<input::TextInput>,
    thinking: usize,
}

impl Editor {
    pub(super) fn new(a: &CustomAction, w: &mut Window, cx: &mut Context<Home>) -> Self {
        let tab = 8 + 2 * a.slot as isize;
        let name = input::field(cx, w, "功能名称", "例如：优化", tab, a.name.clone());
        let prompt = input::field(
            cx,
            w,
            "提示词",
            "例如：优化这段话，使表达更清晰自然。",
            tab + 1,
            a.prompt.clone(),
        );
        name.update(cx, |field, _| field.compact = true);
        prompt.update(cx, |field, _| field.multiline(4));
        for (field, max) in [(&name, 16usize), (&prompt, 6000)] {
            cx.observe_in(field, w, move |this, entity, w, cx| {
                let field = entity.read(cx);
                if field.composing() {
                    return;
                }
                let text = field.query();
                let mut length = 0;
                for c in text.chars() {
                    if length + c.len_utf16() > max {
                        let range = length..text.encode_utf16().count();
                        entity.update(cx, |field, cx| {
                            field.replace_text_in_range(Some(range), "", w, cx)
                        });
                        break;
                    }
                    length += c.len_utf16();
                }
                if let Some(p) = this.prompts.as_mut()
                    && p.notice.take().is_some()
                {
                    cx.notify();
                }
            })
            .detach();
        }
        Self {
            id: a.id.clone(),
            name,
            prompt,
            thinking: a.thinking,
        }
    }
    fn field(field: &Entity<input::TextInput>) -> Div {
        div()
            .rounded_md()
            .min_w_0()
            .bg(rgb(0xffffff))
            .border_1()
            .border_color(rgb(0xd7e1ec))
            .overflow_hidden()
            .child(field.clone())
    }
}

pub(super) enum Change {
    Add,
    Delete(usize),
    Toggle(Tool),
    Save,
}

impl Home {
    pub(super) fn custom_settings(&self) -> Option<&Toolbar> {
        self.prompts.as_ref()?.settings.as_ref().ok()
    }
    // The host keeps a lightweight list for launch. Only refresh it after the
    // encrypted preference was written, never for a keystroke.
    pub(super) fn save_actions(
        &mut self,
        next: Toolbar,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(p) = &mut self.prompts else {
            return false;
        };
        let changed = p.settings.as_ref().is_ok_and(|s| s.custom != next.custom);
        if let Err(e) = next.save() {
            p.notice = Some(Err(e));
            self.message = Some("请检查划词功能名称和提示词");
            cx.notify();
            return false;
        }
        p.settings = Ok(next);
        self.message = if changed && Self::request(w, RELOAD_CUSTOM) == 0 {
            Some("设置已保存，托盘尚未响应，请重新保存")
        } else if self.toolbar.empty()
            && !p
                .settings
                .as_ref()
                .is_ok_and(|s| s.custom.iter().any(|a| a.enabled))
        {
            Some("未启用任何功能，划词时不会显示工具栏")
        } else {
            None
        };
        cx.notify();
        true
    }
    pub(super) fn change_custom(&mut self, change: Change, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.prompts else {
            return;
        };
        let Ok(mut next) = p.settings.clone() else {
            return;
        };
        next.translate = p.translate.read(cx).query().trim().to_owned();
        next.explain = p.explain.read(cx).query().trim().to_owned();
        for item in &mut next.custom {
            let Some(e) = p.custom.iter().find(|e| e.id == item.id) else {
                return;
            };
            item.name = e.name.read(cx).query().trim().to_owned();
            item.prompt = e.prompt.read(cx).query().trim().to_owned();
            item.thinking = e.thinking;
        }
        let mut added = false;
        let feedback = match change {
            Change::Save => "划词工具设置已保存",
            Change::Toggle(tool) => {
                let Some(item) = next
                    .custom
                    .iter_mut()
                    .find(|item| Some(item.slot) == tool.slot())
                else {
                    return;
                };
                item.enabled = !item.enabled;
                "划词工具设置已更新"
            }
            Change::Delete(i) => {
                let Some(item) = next.custom.get(i) else {
                    return;
                };
                let Some(hwnd) = handle(w) else {
                    return;
                };
                let question = format!("确定删除自定义功能“{}”？", item.name);
                let wide: Vec<u16> = question.encode_utf16().chain([0]).collect();
                if unsafe {
                    MessageBoxW(
                        hwnd,
                        wide.as_ptr(),
                        windows_sys::core::w!("Highlighter"),
                        MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
                    )
                } != IDYES
                {
                    return;
                }
                let removed = next.custom.remove(i);
                for a in &mut next.custom {
                    if a.position > removed.position {
                        a.position -= 1;
                    }
                }
                "自定义功能已删除"
            }
            Change::Add => {
                let Some(slot) = (0..CUSTOM_LIMIT as u8)
                    .find(|slot| !next.custom.iter().any(|a| a.slot == *slot))
                else {
                    return;
                };
                let serial = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos();
                let position = self.toolbar.order.len() + next.custom.len()
                    - usize::from(!self.toolbar.enabled(Tool::Open));
                next.custom.push(CustomAction {
                    id: format!("native-{serial:x}-{slot}"),
                    slot,
                    position,
                    name: "新功能".into(),
                    prompt: "请根据要求处理这段文字。".into(),
                    enabled: true,
                    thinking: 2,
                });
                added = true;
                "已添加自定义功能"
            }
        };
        if !self.save_actions(next, w, cx) {
            return;
        }
        let Some(p) = &mut self.prompts else {
            return;
        };
        let Ok(saved) = &p.settings else {
            return;
        };
        p.custom
            .retain(|e| saved.custom.iter().any(|a| a.id == e.id));
        if added && let Some(last) = saved.custom.last() {
            let edit = Editor::new(last, w, cx);
            edit.name
                .update(cx, |field, cx| field.focus_and_select_all(w, cx));
            p.custom.push(edit);
            p.scroll.scroll_to_bottom();
        }
        p.notice = Some(Ok(feedback));
        cx.notify();
    }
    pub(super) fn custom_cards(&self, mut page: Div, cx: &mut Context<Self>) -> Div {
        let Some(p) = &self.prompts else {
            return page;
        };
        let full = p.custom.len() >= CUSTOM_LIMIT;
        page =
            page.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mt(px(8.))
                    .child(title("自定义 AI 功能"))
                    .child(
                        control("add-custom", "添加功能", false)
                            .when(full, |v| v.opacity(0.45).cursor(gpui::CursorStyle::Arrow))
                            .when(!full, |v| {
                                v.on_click(cx.listener(|this, _, w, cx| {
                                    this.change_custom(Change::Add, w, cx)
                                }))
                            }),
                    ),
            );
        if p.custom.is_empty() {
            return page.child(
                row()
                    .justify_center()
                    .child(note("暂无自定义功能，点击“添加功能”创建。")),
            );
        }
        if full {
            page = page.child(note("最多可创建 12 个自定义功能。"));
        }
        for (i, e) in p.custom.iter().enumerate() {
            let thinking = e.thinking;
            let actions = div()
                .flex()
                .items_end()
                .gap(px(12.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child("功能名称")
                        .child(Editor::field(&e.name)),
                )
                .child(
                    div().child("思考强度").child(
                        control(("custom-thinking", i), THINKING[thinking], false)
                            .w(px(104.))
                            .h(px(34.))
                            .justify_between()
                            .child("⌄")
                            .on_click(cx.listener(move |this, _, w, cx| {
                                if let Some(level) = toolbar::choose(&THINKING, thinking, w)
                                    && let Some(p) = &mut this.prompts
                                    && let Some(editor) = p.custom.get_mut(i)
                                {
                                    editor.thinking = level;
                                    p.notice = None;
                                    cx.notify();
                                }
                            })),
                    ),
                )
                .child(
                    control(("custom-delete", i), "删除", false)
                        .text_color(rgb(0xaf3441))
                        .h(px(34.))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.change_custom(Change::Delete(i), w, cx)
                        })),
                );
            page = page.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(px(7.))
                    .p(px(14.))
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(0xe0e6ee))
                    .bg(rgb(0xffffff))
                    .child(actions)
                    .child("提示词")
                    .child(Editor::field(&e.prompt))
                    .child(note(
                        "执行时，划词内容会作为用户文本与这条提示词一起发送给 AI。",
                    )),
            );
        }
        page
    }
}
