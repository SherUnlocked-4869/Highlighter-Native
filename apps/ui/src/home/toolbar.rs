use platform_win::locale::tr;
use super::*;
use platform_win::selection::Tool;
mod exclusions;
pub(super) use exclusions::Manual;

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
    super::controls::tab_row(div())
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

pub(super) fn order_heading(title: Div) -> Div {
    div()
        .flex()
        .items_baseline()
        .gap(px(12.))
        .child(title)
        .child(note("拖动项目或使用箭头调整"))
}

const ARROW_SIZE: f32 = 32.;
const ARROW_GAP: f32 = 5.;
pub(super) const ORDER_ARROWS_WIDTH: f32 = 2. * ARROW_SIZE + ARROW_GAP;

pub(super) fn drag_handle() -> Div {
    let tint = gpui::rgb(general::colors().secondary);
    div()
        .flex_none()
        .w(px(26.))
        .h(px(30.))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(2.))
        .children((0..2).map(|_| {
            div().flex().flex_col().gap(px(2.)).children(
                (0..3).map(|_| div().size(px(2.5)).rounded_full().bg(tint)),
            )
        }))
}

pub(super) fn order_arrows<P: 'static>(
    index: usize,
    count: usize,
    cx: &Context<P>,
    on_move: impl Fn(&mut P, usize, &mut Window, &mut Context<P>) + Copy + 'static,
) -> Div {
    let mut moves = div().flex().flex_none().gap(px(ARROW_GAP));
    for (down, arrow, label) in [(false, "\u{e74a}", "上移"), (true, "\u{e74b}", "下移")] {
        let allowed = index < count && if down { index + 1 < count } else { index > 0 };
        moves = moves.child(
            icon_action(if down { "move-down" } else { "move-up" }, tr(label), arrow, allowed)
                .size(px(ARROW_SIZE))
                .when(allowed, |v| {
                    v.on_click(cx.listener(move |this, _, w, cx| {
                        on_move(this, if down { index + 1 } else { index - 1 }, w, cx)
                    }))
                }),
        );
    }
    moves
}

#[derive(Clone)]
struct DragTool(Tool, String);
impl Render for DragTool {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        row()
            .w(px(165.))
            .shadow_md()
            .child(drag_handle())
            .child(self.1.clone())
    }
}

fn description(tool: Tool) -> (&'static str, &'static str) {
    match tool {
        Tool::Copy => ("\u{e8c8}", "复制划词内容到系统剪贴板"),
        Tool::Search => ("\u{e721}", "使用默认浏览器搜索划词内容"),
        Tool::Translate => ("\u{e8c1}", "按照语言方向和翻译提示词翻译划词内容"),
        Tool::ImageTranslate => ("\u{eb9f}", "先核对截图范围，再将选区图片发送给图片翻译模型"),
        Tool::Explain => ("\u{ea80}", "使用解释提示词解读划词内容"),
        Tool::Open => ("\u{e8a7}", "在默认浏览器中打开选中的网址"),
        Tool::SingleLine => ("\u{e8e4}", "将选中的多行文字合并为一行复制"),
        Tool::Lookup => ("\u{e81c}", "使用选中的文字查询剪贴板历史"),
        Tool::Collect => ("\u{e896}", "将选中的原文收录到剪贴板面板"),
        Tool::Todo => ("\u{e73a}", "编辑选中的文字并转为本地待办"),
        _ => ("\u{e734}", "自定义 AI 功能"),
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
            self.settings_sync.edited();
            self.message = (next.empty()
                && !self
                    .custom_settings()
                    .is_some_and(|s| s.any_extra(next)))
            .then_some("未启用任何功能，划词时不会显示工具栏");
        } else {
            self.message = Some("划词工具设置未保存");
        }
        cx.notify();
    }

    fn ordered_tools(&self) -> Vec<Tool> {
        self.custom_settings().map_or_else(
            || self.toolbar.order.to_vec(),
            |s| s.ordered_tools(self.toolbar),
        )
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
        if let Some(s) = &mut custom {
            s.set_extra_order(&buttons);
        }
        let fixed = buttons
            .into_iter()
            .filter(|t| t.slot().is_none() && !matches!(t, Tool::ImageTranslate | Tool::Todo));
        for (slot, tool) in next.order.iter_mut().zip(fixed) {
            *slot = tool;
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
        if matches!(tool, Tool::ImageTranslate | Tool::Todo) {
            if let Some(mut s) = self.custom_settings().cloned() {
                if tool == Tool::Todo {
                    s.todo_button = Some(!s.todo_enabled(self.toolbar));
                } else {
                    s.image_button = Some(!s.image_enabled(self.toolbar));
                }
                self.save_actions(s, w, cx);
            }
            return;
        }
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
                        "选中文字后显示工具栏，可在托盘按应用暂停"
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
                    "仅适用于部分标准 Edit 和 RichEdit 编辑框。临时复制可能与远程剪贴板冲突",
                    21,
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
                    WINC_OCR,
                    "Winc 划词识字",
                    "在本机识别 Winc 选区图像，请先核对预览。需开启自动划词和文字识别",
                    24,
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
            .child(self.manual_section(cx))
            .child(order_heading(self.spot("功能与顺序", heading("功能与顺序"))));
        let buttons = self.ordered_tools();
        let total = buttons.len();
        let mut order = group().py(px(6.));
        let count = buttons.len() - usize::from(!self.toolbar.enabled(Tool::Open));
        for (i, tool) in buttons.into_iter().enumerate() {
            // Do not present the default order as the user's saved order or
            // allow it to be dragged back to the host during the first read.
            if self.states == 0 {
                if i == 0 {
                    order = order.child(entry(total == 1).child(note(
                        if self.settings_sync.reading() { "读取中…" } else { "读取失败" }
                    )));
                } else if self.settings_sync.reading() {
                    order = order.child(entry(i + 1 == total)
                        .child(div().w(px(112.)).h(px(8.)).rounded_full().bg(rgb(0xe0e6ee))));
                }
                continue;
            }
            let custom = self.custom_settings().and_then(|s| s.action(tool));
            let enabled = if tool == Tool::Todo {
                self.custom_settings().is_some_and(|s| s.todo_enabled(self.toolbar))
            } else if tool == Tool::ImageTranslate {
                self.custom_settings().is_some_and(|s| s.image_enabled(self.toolbar))
            } else {
                custom.map_or_else(|| self.toolbar.enabled(tool), |v| v.enabled)
            };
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
                        style.bg(gpui::rgb(general::colors().hover)).border_color(field_focus_color())
                    })
                    .on_drop::<DragTool>(cx.listener(
                        move |this, drag: &DragTool, w, cx| this.move_tool(drag.0, i, w, cx),
                    ))
                })
                .child(
                    drag_handle()
                        .when(!movable, |v| v.opacity(0.35))
                        .when(movable, |v| v.cursor(gpui::CursorStyle::OpenHand)),
                )
                .child(
                    div()
                        .flex_none()
                        .size(px(30.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(gpui::rgb(general::colors().selected))
                        .rounded(general::edge(6.))
                        .child(icon(glyph).text_color(gpui::rgb(general::colors().selected_ink))),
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
            let moves = order_arrows(i, count, cx, move |this, to, w, cx| {
                this.move_tool(tool, to, w, cx)
            });
            order = order.child(item.child(moves));
        }
        self.prompt_settings(
            page.child(order)
                .child(self.spot("内置功能设置", heading("内置功能设置"))),
            cx,
        )
    }
}
