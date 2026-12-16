use super::*;
use platform_win::selection::Tool;

#[derive(Clone, Copy)]
struct DragTool(Tool);
impl Render for DragTool {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        row()
            .w(px(165.))
            .shadow_md()
            .child("⋮⋮")
            .child(self.0.label())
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
    }
}

const ENGINES: [&str; 3] = ["Bing", "百度", "Google"];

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
    fn apply_toolbar(&mut self, next: ToolbarSettings, w: &Window, cx: &mut Context<Self>) {
        if next == self.toolbar {
            return;
        }
        let saved = Self::request(w, TOOLBAR_SET | next.encode() as usize);
        if saved == next.encode() as usize {
            self.toolbar = next;
            self.message = next
                .empty()
                .then_some("未启用任何功能，划词时不会显示工具栏");
        } else {
            self.message = Some("划词工具设置未保存");
        }
        cx.notify();
    }

    fn move_tool(&mut self, tool: Tool, to: usize, w: &Window, cx: &mut Context<Self>) {
        if tool == Tool::Open && !self.toolbar.enabled(tool) {
            return;
        }
        let mut next = self.toolbar;
        next.move_to(tool, to);
        self.apply_toolbar(next, w, cx);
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
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(title("功能与顺序"))
                    .child(note("拖动项目或使用箭头调整")),
            );
        let count = self.toolbar.order.len() - usize::from(!self.toolbar.enabled(Tool::Open));
        for (i, tool) in self.toolbar.order.into_iter().enumerate() {
            let enabled = self.toolbar.enabled(tool);
            let movable = i < count;
            let (glyph, hint) = description(tool);
            let mut item = row()
                .id(("tool-order", tool as usize))
                .when(movable, |v| {
                    v.on_drag(DragTool(tool), |drag, _, _, cx| cx.new(|_| *drag))
                        .drag_over::<DragTool>(|style, _, _, _| {
                            style.bg(rgb(0xe7f1ff)).border_color(rgb(0x548bc9))
                        })
                        .on_drop::<DragTool>(cx.listener(move |this, drag: &DragTool, w, cx| {
                            this.move_tool(drag.0, i, w, cx)
                        }))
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
                        .child(tool.label())
                        .child(note(hint)),
                )
                .child(
                    switch(("toolbar-enabled", tool as usize), tool.label(), enabled).on_click(
                        cx.listener(move |this, _, w, cx| {
                            let mut next = this.toolbar;
                            next.toggle(tool);
                            this.apply_toolbar(next, w, cx);
                        }),
                    ),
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
        let engine = self.toolbar.engine as usize;
        page.child(title("内置功能设置")).child(
            row()
                .child(
                    div()
                        .flex_1()
                        .child("搜索引擎")
                        .child(note("“搜索”功能使用系统默认浏览器打开")),
                )
                .child(
                    control("engine", ENGINES[engine], false)
                        .w(px(114.))
                        .justify_between()
                        .child("⌄")
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if let Some(index) = choose(&ENGINES, engine, w) {
                                let mut next = this.toolbar;
                                next.engine = index as u8;
                                this.apply_toolbar(next, w, cx);
                            }
                        })),
                ),
        )
    }
}
