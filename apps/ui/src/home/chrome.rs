//! Main-window controls and the quick actions page.
use super::*;
use crate::ai;
use highlighter_host::recording as video;
use gpui::{FontWeight, SharedString};

const LINE: u32 = 0xdfe5ec;
const MUTED: u32 = 0x647487;
const INK: u32 = 0x20344a;
const ACCENT: u32 = 0x155fb0;
const WARN: u32 = 0xc17e21;
const OK: u32 = 0x36865e;

pub(super) fn assigned_model(settings: &ai::ModelSettings) -> String {
    let primary = settings
        .assignments
        .iter()
        .find(|assignment| assignment.feature == "chat")
        .or_else(|| settings.assignments.first());
    if let Some(assignment) = primary
        && !assignment.model.is_empty()
        && let Some(provider) = settings
            .providers
            .iter()
            .find(|p| p.id == assignment.provider_id)
    {
        return format!("{} · {}", provider.name, assignment.model);
    }
    "未配置".to_owned()
}

fn cell(label: &'static str, value: impl Into<SharedString>, tone: u32, gap: f32) -> Div {
    let value: SharedString = value.into();
    div()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(7.))
        .text_size(px(12.5))
        .text_color(rgb(MUTED))
        .whitespace_nowrap()
        .when(gap > 0., |d| {
            d.pr(px(gap))
                .mr(px(gap))
                .border_r_1()
                .border_color(rgb(LINE))
        })
        .child(div().flex_none().size(px(6.)).rounded_full().bg(rgb(tone)))
        .child(div().flex_none().child(tr(label)))
        .child(
            div()
                .min_w_0()
                .text_ellipsis()
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(INK))
                .child(value),
        )
}

fn caption_button(close: bool, cx: &Context<Home>) -> Stateful<Div> {
    let (id, title, mark) = if close {
        ("close-home", "关闭", "\u{e8bb}")
    } else {
        ("minimize", "最小化", "\u{e921}")
    };
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(tr(title))
        .tab_index(0)
        .cursor_pointer()
        .flex_none()
        .w(px(48.))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .font_family("Segoe Fluent Icons")
        .font_weight(FontWeight::NORMAL)
        .text_size(px(16.))
        .text_color(rgb(0x445972))
        .focus_visible(|d| d.border_2().border_color(rgb(INK)))
        .hover(move |d| {
            if close {
                d.bg(rgb(0xc63340)).text_color(rgb(0xffffff))
            } else {
                d.bg(rgb(0xeaf0f7)).text_color(rgb(INK))
            }
        })
        .child(mark)
        .on_click(cx.listener(move |this, _, w, cx| {
            this.cancel_recording(w);
            if close {
                if this.close_video_editor(cx) {
                    cx.notify();
                } else if this.system.allow_close() {
                    w.remove_window();
                } else {
                    cx.notify();
                }
            } else {
                w.minimize_window();
            }
        }))
}

impl Home {
    pub(super) fn titlebar(&self, compact: bool, w: &Window, cx: &Context<Self>) -> Div {
        let settings = self.current_route().settings();
        let focused = self.search.focus_handle(cx).is_focused(w);
        let back = if settings {
            Some(("返回主窗", self.last_workspace))
        } else if self.return_to_settings && !self.editing_video(cx) {
            Some(("返回设置", self.last_settings))
        } else {
            None
        };
        let start = div()
            .flex_1().min_w_0().h_full().flex().items_center().pl(px(12.)).gap(px(6.))
            .when(compact, |d| d.child(
                div().id("open-nav").role(Role::Button).tab_index(0)
                    .aria_label(tr("菜单"))
                    .cursor_pointer().rounded_md().p(px(7.)).child(icon("\u{e700}"))
                    .hover(|v| v.bg(rgb(0xe0ecfa)).text_color(gpui::rgb(general::colors().selected_ink)))
                    .focus_visible(|v| v.border_1().border_color(rgb(INK)))
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.toggle_drawer(w, cx);
                    }))
            ));
        let start = if let Some((label, Route(page, tab))) = back {
            start.child(control("home-back", label, false).tab_index(0)
                .border_color(rgb(LINE)).gap(px(6.)).child(icon("\u{e72b}").text_size(px(14.)))
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.navigate(page, tab, w, cx);
                    this.return_to_settings = false;
                })))
                .child(crate::window_frame::title_region().flex_1().h_full())
        } else {
            start.child(crate::window_frame::title_region().flex_1().h_full().flex().items_center()
                .gap(px(9.)).text_size(px(16.)).font_weight(FontWeight::SEMIBOLD)
                .child(div().size(px(26.)).flex_none().flex().items_center().justify_center()
                    .rounded(px(7.)).bg(gpui::rgb(general::colors().primary))
                    .child(icon("\u{e70f}").text_size(px(16.)).text_color(general::on_accent())))
                .child("Highlighter"))
        };
        div()
            .flex_none().flex().h(px(52.)).items_center()
            .child(start)
            .child(
                div().flex_none().flex().items_center().gap(px(8.))
                    .w(px(if compact { 272. } else { 384. }))
                    .min_h(px(34.)).px(px(10.)).rounded(general::edge(8.))
                    .bg(rgb(0xffffff).alpha(if focused || crate::tones::high_contrast() { 1. } else { 0.70 }))
                    .border_1().border_color(if focused { field_focus_color() } else { rgb(LINE) })
                    .when(focused, |d| d.shadow_sm())
                    .child(icon("\u{e721}").text_size(px(15.)))
                    .child(div().flex_1().min_w_0().child(self.search.clone()))
                    .child(note("Ctrl+K").flex_none().text_size(px(11.)).px(px(5.)).py(px(1.))
                        .rounded(px(4.)).border_1().border_color(rgb(LINE)))
            )
            .child(div().flex_1().flex().h_full()
                .child(crate::window_frame::title_region().flex_1().h_full())
                .child(caption_button(false, cx))
                .child(caption_button(true, cx)))
    }

    // Read once when creating the home window. Subsequent renders can use
    // the model page's last successful save without opening the key store.
    pub(super) fn rail_model() -> Option<String> {
        ai::models().ok().map(|settings| assigned_model(&settings))
    }

    pub(super) fn status_rail(&self, w: &Window, cx: &mut Context<Self>) -> Div {
        if !matches!(self.page, 0 | 3 | 4) || (self.page == 3 && self.tab == 2) {
            return div();
        }
        let narrow = crate::window_frame::breakpoint_width(w) < px(960.);
        let gap = if narrow { 8. } else { 18. };
        let model = if self.page == 4
            && let Some(models) = &self.models
        {
            models.read(cx).rail_model()
        } else {
            self.rail_model.clone()
        };
        let model = model.unwrap_or_else(|| "读取失败".to_owned());
        let (model, tone) = match model.as_str() {
            "读取失败" | "未配置" => (tr(&model).to_owned(), WARN),
            _ => (model, ACCENT),
        };
        // Host replies carry conflict and availability flags in the high
        // bits. Count saved key chords independent of registration status.
        let configured = self.keys.iter().filter(|&&key| key as u32 != 0).count();
        let readable = self.states != 0 && self.keys.iter().all(|key| *key != 0);
        let keys = if readable {
            platform_win::tr_format!(
                "{configured}/{} 已配置",
                "{configured}/{} set",
                "{configured}/{} 已設定",
                KEY_COMMANDS.len()
            )
        } else {
            tr("读取失败").to_owned()
        };
        let key_tone = if !readable || configured == 0 {
            WARN
        } else {
            OK
        };
        let (engine, engine_tone) = if !self.general.ocr_enabled() {
            ("已关闭", MUTED)
        } else {
            match &self.capture_form.ocr.engine {
                ocr::Engine::Unknown | ocr::Engine::Paddle(_)
                    if self.capture_form.ocr.runtime == OCR_FALLBACK =>
                {
                    ("Windows OCR", WARN)
                }
                ocr::Engine::Unknown if self.capture_form.ocr.runtime == OCR_WARM => ("PaddleOCR v4", OK),
                ocr::Engine::Unknown => ("本机识字", MUTED),
                ocr::Engine::Checking => ("检查中", MUTED),
                ocr::Engine::Paddle(_) => ("PaddleOCR v4", OK),
                ocr::Engine::Windows(Some(names)) if !names.is_empty() => ("Windows OCR", OK),
                ocr::Engine::Windows(_) => ("Windows OCR", WARN),
            }
        };
        div()
            .flex_none()
            .w_full()
            .h(px(34.))
            .px(px(if narrow { 14. } else { 24. }))
            .flex()
            .items_center()
            .overflow_hidden()
            .bg(self.general.surface(0xfafcfe))
            .border_t_1()
            .border_color(rgb(LINE))
            .child(cell("文字识别", tr(engine), engine_tone, gap).flex_none())
            .child(cell("模型", model, tone, gap))
            .child(cell("快捷键", keys, key_tone, 0.).flex_none())
    }

    fn quick_tabs(&self, cx: &Context<Self>) -> Div {
        let mut tabs = div().flex().gap(px(12.)).border_b_1().border_color(rgb(LINE));
        for (i, &name) in TABS[..SHORTCUTS_TAB].iter().enumerate() {
            let active = self.tab == i;
            tabs = tabs.child(
                div().id(("quick-tab", i)).track_focus(&self.quick_focus[i])
                    .role(Role::Button).aria_label(tr(name)).tab_index(0)
                    .aria_toggled(if active { Toggled::True } else { Toggled::False })
                    .px(px(10.)).py(px(8.)).text_size(px(15.))
                    .cursor_pointer().border_b_2().border_color(gpui::transparent_black())
                    .when(active, |d| d.border_color(rgb(ACCENT)).font_weight(FontWeight::SEMIBOLD))
                    .hover(|v| v.bg(rgb(0xe3edf7)))
                    .focus_visible(|v| v.border_color(rgb(INK)).bg(rgb(0xe0ecfa)))
                    .child(tr(name))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.navigate(0, i, w, cx);
                        w.focus(&this.quick_focus[i], cx);
                    })),
            );
        }
        tabs
    }

    pub(super) fn refresh_quick_recording(&mut self, owner: HWND) {
        self.quick_recording = video::unpack(Self::request_from(owner, RECORD_STATUS));
    }

    pub(super) fn desktop_status(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(owner) = handle(w) {
            self.refresh_quick_recording(owner);
        }
        self.show_bridge(w, cx);
    }

    fn quick_action(&self, cmd: usize, name: &'static str) -> (&'static str, bool) {
        let status = &self.quick_recording;
        match cmd {
            RECORD_TOGGLE => match status.phase {
                0 => ("无法读取录制状态", false),
                video::PHASE_STARTING => ("取消录制", true),
                video::PHASE_RECORDING | video::PHASE_PAUSED => ("停止录制", true),
                video::PHASE_STOPPING => ("正在停止录制...", false),
                _ => ("开始全屏录制", true),
            },
            RECORD_TOGGLE_PAUSE => match status.phase {
                video::PHASE_RECORDING => ("暂停录制", true),
                video::PHASE_PAUSED => ("继续录制", status.error_code != video::ERROR_WINDOW_MINIMIZED),
                _ => ("暂停录制", false),
            },
            TOGGLE_PROXY => self.bridge_action(),
            _ => (name, true),
        }
    }

    fn quick_row(&self, command: QuickCommand, cx: &mut Context<Self>) -> Div {
        let (cmd, name, detail, mark) = command;
        let shortcuts = self.tab == SHORTCUTS_TAB;
        let row = div().flex_none().flex().items_center().gap(px(6.))
            .min_h(px(if general::compact() { 44. } else { 54. }))
            .px(px(6.)).py(px(4.)).rounded(px(7.)).border_1()
            .border_color(gpui::transparent_black()).text_size(px(14.));
        let row = self.spot(name, row);
        let (caption, enabled) = self.quick_action(cmd, name);
        let label = tr(if shortcuts { name } else { caption });
        let mark = icon(mark).flex_none().w(px(20.)).text_size(px(18.));
        let row = if shortcuts {
            row.child(mark).child(div().flex_1().min_w_0().child(label))
        } else {
            let launch = div()
                .id(("home-action", cmd))
                .role(Role::Button)
                .aria_label(format!("{label} · {}", tr(detail)))
                .flex_1().min_w_0().min_h(px(34.)).flex().items_center().gap(px(8.))
                .py(px(4.)).px(px(6.)).rounded(general::edge(6.))
                .border_1().border_color(gpui::transparent_black())
                .child(mark)
                .child(div().flex_1().min_w_0().child(label)
                    .when(cmd == EXPLAIN_CLIPBOARD, |d| d.child(note(detail)))
                    .when(cmd == RECORD_TOGGLE_PAUSE && !enabled, |d| {
                        d.child(note(if self.quick_recording.phase == video::PHASE_PAUSED {
                            "请先还原录制窗口"
                        } else { "录制中可用" }))
                    }));
            if enabled {
                row.hover(|v| v.bg(rgb(0xf2f6fb))).child(launch
                    .tab_index(0).cursor_pointer()
                    .hover(|v| v.bg(rgb(0xe0ecfa)).text_color(gpui::rgb(general::colors().selected_ink)))
                    .active(|v| v.bg(gpui::rgb(general::colors().pressed)))
                    .focus_visible(|d| d.border_color(rgb(INK)))
                    .on_click(cx.listener(move |this, _, w, cx| match cmd {
                        REGION_DELAY => this.ask_delay(w, cx),
                        OPEN_GALLERY => this.navigate(6, 0, w, cx),
                        EXPLAIN_CLIPBOARD => this.explain_clipboard(w, cx),
                        TOGGLE_PROXY => this.toggle_bridge(w, cx),
                        RECORD_TOGGLE | RECORD_TOGGLE_PAUSE => {
                            // A hotkey may have changed the action since the last paint.
                            let Some(owner) = handle(w) else { return };
                            this.refresh_quick_recording(owner);
                            if this.quick_action(cmd, name) == (caption, true) {
                                this.send(cmd, w, cx);
                                this.refresh_quick_recording(owner);
                            }
                            cx.notify();
                        }
                        _ => this.send(cmd, w, cx),
                    })))
            } else {
                row.child(launch.cursor_default().text_color(rgb(MUTED)).bg(rgb(0xf3f6fa)))
            }
        };
        row.child(self.shortcut(cmd, cx).tab_index(0).rounded(px(6.))
            .font_family("Cascadia Mono").focus_visible(|d| d.border_color(rgb(INK))))
    }

    fn quick_group(&self, title: &'static str, rows: &[QuickCommand], paired: bool, cx: &mut Context<Self>) -> Div {
        let mut card = div().w_full().p(px(4.)).bg(self.general.surface(0xffffff))
            .rounded(general::radius()).border_1().border_color(rgb(LINE));
        for (index, pair) in rows.chunks(if paired { 2 } else { 1 }).enumerate() {
            let mut line = div().flex().when(index > 0, |d| d.border_t_1().border_color(rgb(LINE)));
            for &command in pair {
                line = line.child(div().flex_1().min_w_0().child(self.quick_row(command, cx)));
            }
            card = card.child(line);
        }
        div().flex_1().min_w_0()
            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD)
                .mb(px(8.)).child(tr(title)))
            .child(card)
    }

    pub(super) fn quick_page(&self, w: &Window, cx: &mut Context<Self>) -> Div {
        let width = f32::from(crate::window_frame::breakpoint_width(w));
        let wide = width - navigation::sidebar_width(width) - 48. >= platform_win::locale::pick(740., 880., 740.);
        let shortcuts = self.tab == SHORTCUTS_TAB;
        let description = if shortcuts {
            "点击右侧按键框后录入组合键（输入法组合键等无效按键会被忽略），右键可清除。红色警告表示快捷键冲突或不可用。"
        } else {
            "点击操作名称执行，点击右侧按键框修改快捷键。"
        };
        let mut page = div().w_full().flex().flex_col().gap(px(if general::compact() { 10. } else { 16. }))
            .child(note(description).text_size(px(13.)))
            .when(!shortcuts, |d| d.child(self.quick_tabs(cx)));
        for (tab, labels) in [
            ["范围", "识别", "输出"],
            ["查找", "贴图与画布", "录屏与代理"],
        ].into_iter().enumerate() {
            if !shortcuts && tab != self.tab { continue; }
            let rows = QUICK_GROUPS[tab];
            let (scope, rest) = rows.split_at(5);
            let (tools, output) = rest.split_at(4);
            if shortcuts {
                page = page.child(title(TABS[tab]));
            }
            let left = self.quick_group(labels[0], scope, false, cx);
            let right = self.quick_group(labels[1], tools, false, cx);
            page = if wide {
                page.child(div().flex().items_start().gap(px(16.)).child(left).child(right))
            } else {
                page.child(left.flex_none()).child(right.flex_none())
            };
            page = page.child(self.quick_group(labels[2], output, wide, cx).flex_none());
        }
        if shortcuts {
            page = page.child(self.quick_group("划词工具", QUICK_GROUPS[SHORTCUTS_TAB], false, cx).flex_none());
        }
        page
    }
}
