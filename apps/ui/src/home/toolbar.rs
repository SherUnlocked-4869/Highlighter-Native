use platform_win::locale::tr;
use super::*;
use platform_win::selection::Tool;

pub(super) fn group() -> Div {
    div()
        .w_full()
        .flex_none()
        .flex()
        .flex_col()
        .px(px(18.))
        .py(px(8.))
        .rounded(general::radius())
        .border_1()
        .border_color(rgb(0xe0e6ee))
        .bg(rgb(0xffffff))
}

pub(super) fn entry(last: bool) -> Div {
    div()
        .w_full()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(14.))
        .min_h(px(if general::compact() { 44. } else { 56. }))
        .py(px(6.))
        .when(!last, |row| row.border_b_1().border_color(rgb(0xe0e6ee)))
}

pub(super) fn heading(label: &'static str) -> Div {
    title(label).mt(px(12.)).mb(px(4.))
}

#[derive(Clone)]
struct DragTool(Tool, String);
impl Render for DragTool {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        row()
            .w(px(165.))
            .shadow_md()
            .child("⋮⋮")
            .child(self.1.clone())
    }
}

fn description(tool: Tool) -> (&'static str, &'static str) {
    match tool {
        Tool::Copy => ("\u{e8c8}", "复制划词内容到系统剪贴板"),
        Tool::Search => ("\u{e721}", "使用默认浏览器搜索划词内容"),
        Tool::Translate => ("\u{e8c1}", "按照语言方向和翻译提示词翻译划词内容"),
        Tool::Explain => ("\u{ea80}", "使用解释提示词解读划词内容"),
        Tool::Open => ("\u{e8a7}", "在默认浏览器中打开选中的网址"),
        Tool::SingleLine => ("\u{e8e4}", "将选中的多行文字合并为一行复制"),
        Tool::Lookup => ("\u{e81c}", "使用选中的文字查询剪贴板历史"),
        Tool::Collect => ("\u{e896}", "将选中的原文收录到剪贴板面板"),
        _ => ("\u{e734}", "自定义 AI 功能"),
    }
}

// Keep names supplied by users (models, providers, tags) out of the catalog.
pub(super) fn choose_setting(names: &[&str], current: usize, w: &Window) -> Option<usize> {
    let captions: Vec<_> = names.iter().map(|name| tr(name)).collect();
    choose(&captions, current, w)
}

pub(crate) fn choose(names: &[&str], current: usize, w: &Window) -> Option<usize> {
    let hwnd = handle(w)?;
    let mut point = Default::default();
    unsafe {
        if GetCursorPos(&mut point) == 0 {
            return None;
        }
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        for (i, name) in names.iter().enumerate() {
            let text: Vec<_> = name.encode_utf16().chain(Some(0)).collect();
            let flags = MF_STRING | if i == current { MF_CHECKED } else { 0 };
            if AppendMenuW(menu, flags, i + 1, text.as_ptr()) == 0 {
                DestroyMenu(menu);
                return None;
            }
        }
        let id = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTALIGN,
            point.x,
            point.y,
            0,
            hwnd,
            std::ptr::null(),
        );
        DestroyMenu(menu);
        (id as usize)
            .checked_sub(1)
            .filter(|idx| *idx < names.len())
    }
}

impl Home {
    pub(super) fn apply_toolbar(
        &mut self,
        next: ToolbarSettings,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        if next == self.toolbar {
            return;
        }
        let saved = Self::request(w, TOOLBAR_SET | next.encode() as usize);
        if saved == next.encode() as usize {
            self.toolbar = next;
            self.message = (next.empty()
                && !self
                    .custom_settings()
                    .is_some_and(|s| s.custom.iter().any(|a| a.enabled)))
            .then_some("未启用任何功能，划词时不会显示工具栏");
        } else {
            self.message = Some("划词工具设置未保存");
        }
        cx.notify();
    }

    fn ordered_tools(&self) -> Vec<Tool> {
        let mut buttons = self.toolbar.order.to_vec();
        if let Some(settings) = self.custom_settings() {
            for a in settings.ordered() {
                if let Some(tool) = Tool::custom(a.slot) {
                    buttons.insert(a.position.min(buttons.len()), tool);
                }
            }
        }
        if !self.toolbar.enabled(Tool::Open) {
            buttons.retain(|v| *v != Tool::Open);
            buttons.push(Tool::Open);
        }
        buttons
    }

    fn apply_order(
        &mut self,
        buttons: Vec<Tool>,
        mut next: ToolbarSettings,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        // Sorting saves the current prompt drafts together with the order.
        // Optional-action switches only change the saved list, as in the original.
        let sorting = next == self.toolbar;
        let mut custom = if sorting && self.custom_settings().is_some() {
            let Some(editor) = self.toolbar_editor(cx) else {
                return;
            };
            Some(editor)
        } else {
            self.custom_settings().cloned()
        };
        let mut builtin = 0;
        for (pos, tool) in buttons.into_iter().enumerate() {
            if let Some(slot) = tool.slot() {
                if let Some(s) = &mut custom
                    && let Some(a) = s.custom.iter_mut().find(|v| v.slot == slot)
                {
                    a.position = pos;
                }
            } else {
                next.order[builtin] = tool;
                builtin += 1;
            }
        }
        let old = self.toolbar;
        if sorting && let Some(engine) = self.prompts.as_ref().and_then(|p| p.engine) {
            next.engine = engine;
        }
        self.apply_toolbar(next, w, cx);
        if self.toolbar != next {
            return;
        }
        if let Some(settings) = custom
            && self.custom_settings() != Some(&settings)
            && !self.save_actions(settings, w, cx)
        {
            self.apply_toolbar(old, w, cx);
            self.message = Some("划词功能顺序未保存");
        } else if sorting && let Some(p) = &mut self.prompts {
            p.engine = None;
        }
    }
    fn move_tool(&mut self, tool: Tool, to: usize, w: &Window, cx: &mut Context<Self>) {
        let mut buttons = self.ordered_tools();
        let Some(from) = buttons.iter().position(|v| *v == tool) else {
            return;
        };
        let count = buttons.len() - usize::from(!self.toolbar.enabled(Tool::Open));
        if from == to || from >= count || to >= count {
            return;
        }
        buttons.remove(from);
        buttons.insert(to, tool);
        self.apply_order(buttons, self.toolbar, w, cx);
        if self.ordered_tools().get(to) == Some(&tool) {
            let mut pulse = motion::Pulse::default();
            pulse.start(cx);
            self.moved_tool = Some((tool as usize, pulse));
        }
    }
    fn toggle_tool(&mut self, tool: Tool, w: &mut Window, cx: &mut Context<Self>) {
        if tool.slot().is_some() {
            self.change_custom(custom::Change::Toggle(tool), w, cx);
            return;
        }
        let mut next = self.toolbar;
        next.toggle(tool);
        if tool == Tool::Open {
            let mut order = self.ordered_tools();
            order.retain(|v| *v != tool);
            order.push(tool);
            self.apply_order(order, next, w, cx);
        } else {
            self.apply_toolbar(next, w, cx);
        }
    }

    pub(super) fn toolbar_page(&self, container: Div, cx: &mut Context<Self>) -> Div {
        let basics = group()
            .child(
                self.setting(
                    AUTO_SELECTION,
                    "启用自动划词",
                    if self.states & (1 << 23) != 0 {
                        "划词监听未能启动，关闭后重新开启可重试"
                    } else {
                        "选中文本后显示已启用的快捷操作"
                    },
                    8,
                    cx,
                )
                .rounded(px(0.))
                .border_0()
                .border_b_1()
                .px_0()
                .py(px(6.)),
            )
            .child(
                self.setting(
                    CLIP_FALLBACK,
                    "剪贴板兼容模式",
                    "仅在无法直接读取选区的应用中启用；可能与远程剪贴板软件冲突",
                    21,
                    cx,
                )
                .rounded(px(0.))
                .border_0()
                .px_0()
                .py(px(6.)),
            );
        let page = container
            .child(note("自定义工具栏顺序、内置提示词和你自己的 AI 功能。").text_size(px(13.)))
            .child(heading("工具栏"))
            .child(basics)
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(12.))
                    .child(self.spot("功能与顺序", heading("功能与顺序")))
                    .child(note("拖动项目或使用箭头调整")),
            );
        let buttons = self.ordered_tools();
        let total = buttons.len();
        let mut order = group().py(px(6.));
        let count = buttons.len() - usize::from(!self.toolbar.enabled(Tool::Open));
        for (i, tool) in buttons.into_iter().enumerate() {
            let custom = self.custom_settings().and_then(|s| s.action(tool));
            let enabled = custom.map_or_else(|| self.toolbar.enabled(tool), |v| v.enabled);
            let movable = i < count;
            let (glyph, description) = description(tool);
            let label = custom.map_or_else(|| tr(tool.label()).to_owned(), |v| v.name.clone());
            let hint = custom.map_or_else(
                || tr(description).to_owned(),
                |v| {
                    format!(
                        "{} · {}",
                        tr("自定义 AI 功能"),
                        v.prompt
                            .chars()
                            .take(80)
                            .collect::<String>()
                            .replace(['\r', '\n'], " ")
                    )
                },
            );
            let item = self
                .spot(tool.label(), entry(i + 1 == total).gap(px(8.)))
                .id(("tool-order", tool as usize))
                .when_some(self.moved_tool.filter(|(id, _)| *id == tool as usize), |v, (_, pulse)| {
                    pulse.row(v, super::field_focus_color(), 100.)
                })
                .when(movable, |v| {
                    v.on_drag(DragTool(tool, label.clone()), |drag, _, _, cx| {
                        cx.new(|_| drag.clone())
                    })
                    .drag_over::<DragTool>(|style, _, _, _| {
                        style.bg(rgb(0xe7f1ff)).border_color(rgb(0x548bc9))
                    })
                    .on_drop::<DragTool>(cx.listener(
                        move |this, drag: &DragTool, w, cx| this.move_tool(drag.0, i, w, cx),
                    ))
                })
                .child(
                    note("⋮⋮")
                        .flex_none()
                        .px(px(4.))
                        .text_size(px(18.))
                        .when(movable, |v| v.cursor(gpui::CursorStyle::OpenHand)),
                )
                .child(
                    div()
                        .flex_none()
                        .size(px(30.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgb(0xe9f2fc))
                        .rounded_md()
                        .child(icon(glyph).text_color(rgb(0x155fb0))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_size(px(14.))
                                .child(label.clone()),
                        )
                        .child(note(hint).mt(px(3.)).max_w(px(560.))),
                )
                .child(
                    switch(("toolbar-enabled", tool as usize), tool.label(), enabled)
                        .aria_label(label)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.toggle_tool(tool, w, cx);
                        })),
                );
            let mut moves = div().flex().flex_none().gap(px(5.));
            for (down, arrow, label) in [(false, "↑", "上移"), (true, "↓", "下移")] {
                let allowed = movable && if down { i + 1 < count } else { i > 0 };
                moves = moves.child(
                    control(("toolbar-move", 2 * i + usize::from(down)), arrow, false)
                        .aria_label(tr(label))
                        .size(px(32.))
                        .text_size(px(15.))
                        .px_0()
                        .when(!allowed, |v| {
                            v.tab_stop(false).opacity(0.35).cursor(gpui::CursorStyle::Arrow)
                        })
                        .when(allowed, |v| {
                            v.on_click(cx.listener(move |this, _, w, cx| {
                                this.move_tool(tool, if down { i + 1 } else { i - 1 }, w, cx)
                            }))
                        }),
                );
            }
            order = order.child(item.child(moves));
        }
        self.prompt_settings(
            page.child(order)
                .child(self.spot("内置功能设置", heading("内置功能设置"))),
            cx,
        )
    }
}
