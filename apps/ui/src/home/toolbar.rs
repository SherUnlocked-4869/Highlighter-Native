use super::*;
use platform_win::selection::Tool;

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
        let mut custom = self.custom_settings().cloned();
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
        let mut page = container
            .child(title("工具栏"))
            .child(self.setting(
                AUTO_SELECTION,
                "启用划词工具栏",
                "选中文本后显示已启用的快捷操作",
                8,
                cx,
            ))
            .child(self.setting(
                CLIP_FALLBACK,
                "剪贴板兼容模式",
                "仅在无法直接读取选区的应用中启用；可能与远程剪贴板软件冲突",
                21,
                cx,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(self.spot("功能与顺序", title("功能与顺序")))
                    .child(note("拖动项目或使用箭头调整")),
            );
        let buttons = self.ordered_tools();
        let count = buttons.len() - usize::from(!self.toolbar.enabled(Tool::Open));
        for (i, tool) in buttons.into_iter().enumerate() {
            let custom = self.custom_settings().and_then(|s| s.action(tool));
            let enabled = custom.map_or_else(|| self.toolbar.enabled(tool), |v| v.enabled);
            let movable = i < count;
            let (glyph, description) = description(tool);
            let label = custom.map_or_else(|| tool.label().to_owned(), |v| v.name.clone());
            let hint = custom.map_or_else(
                || description.to_owned(),
                |v| {
                    format!(
                        "自定义 AI 功能 · {}",
                        v.prompt
                            .chars()
                            .take(80)
                            .collect::<String>()
                            .replace(['\r', '\n'], " ")
                    )
                },
            );
            let mut item = self
                .spot(tool.label(), row())
                .id(("tool-order", tool as usize))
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
                        .text_size(px(17.))
                        .when(movable, |v| v.cursor(gpui::CursorStyle::OpenHand)),
                )
                .child(icon(glyph))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(label.clone())
                        .child(note(hint).text_ellipsis()),
                )
                .child(
                    switch(("toolbar-enabled", tool as usize), tool.label(), enabled)
                        .aria_label(label)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.toggle_tool(tool, w, cx);
                        })),
                );
            for (down, arrow, label) in [(false, "↑", "上移"), (true, "↓", "下移")] {
                let allowed = movable && if down { i + 1 < count } else { i > 0 };
                item = item.child(
                    control(("toolbar-move", 2 * i + usize::from(down)), arrow, false)
                        .aria_label(label)
                        .w(px(30.))
                        .px_0()
                        .when(!allowed, |v| {
                            v.opacity(0.35).cursor(gpui::CursorStyle::Arrow)
                        })
                        .when(allowed, |v| {
                            v.on_click(cx.listener(move |this, _, w, cx| {
                                this.move_tool(tool, if down { i + 1 } else { i - 1 }, w, cx)
                            }))
                        }),
                );
            }
            page = page.child(item);
        }
        self.prompt_settings(page.child(title("内置功能设置")), cx)
    }
}
