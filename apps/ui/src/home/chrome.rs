//! Main-window controls and the quick actions page.
use super::*;
use crate::ai;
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
        .text_size(px(11.5))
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
    pub(super) fn narrow_sidebar(&self, w: &Window) -> bool {
        let width = crate::window_frame::breakpoint_width(w);
        if self.page == 0 {
            width <= px(920.)
        } else {
            width < px(840.)
        }
    }
    pub(super) fn titlebar(&self, heading: &'static str, cx: &mut Context<Self>) -> Div {
        div()
            .flex_none()
            .flex()
            .h(px(48.))
            .items_center()
            .bg(self.general.surface(0xfcfdff))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                crate::window_frame::title_region()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pl(px(24.))
                    .flex()
                    .items_center()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(heading),
            )
            .child(caption_button(false, cx))
            .child(caption_button(true, cx))
    }

    // Read once when creating the home window. Subsequent renders can use
    // the model page's last successful save without opening the key store.
    pub(super) fn rail_model() -> Option<String> {
        ai::models().ok().map(|settings| assigned_model(&settings))
    }

    pub(super) fn status_rail(&self, w: &Window, cx: &mut Context<Self>) -> Div {
        if !matches!(self.page, 0 | 3 | 4) {
            return div();
        }
        let narrow = self.narrow_sidebar(w);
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
            .bg(self.general.surface(0xfcfdff))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(cell("识别引擎", tr(engine), engine_tone, gap).flex_none())
            .child(cell("模型", model, tone, gap))
            .child(cell("热键", keys, key_tone, 0.).flex_none())
    }

    pub(super) fn page_tabs(&self, labels: &[&'static str], cx: &Context<Self>) -> Div {
        let page = self.page;
        let mut tabs = div()
            .flex()
            .flex_wrap()
            .items_center()
            .max_w_full()
            .gap(px(4.))
            .p(px(3.))
            .rounded(px(13.))
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(0xeff3f8));
        for (i, &label) in labels.iter().enumerate() {
            let label = tr(label);
            let active = self.tab == i;
            let tab = div()
                .id(("home-tab", page * 8 + i))
                .when(page == 0, |d| d.track_focus(&self.quick_focus[i]))
                .role(Role::Button)
                .aria_label(label)
                .aria_toggled(if active {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .tab_index(0)
                .min_h(px(30.))
                .px(px(12.))
                .py(px(4.))
                .rounded_full()
                .flex()
                .items_center()
                .border_1()
                .border_color(gpui::transparent_black())
                .cursor_pointer()
                .text_size(px(13.))
                .text_color(rgb(0x445972))
                .when(active, |d| {
                    d.bg(rgb(0xffffff))
                        .border_color(rgb(0xcdd8e5))
                        .text_color(rgb(INK))
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .when(!active, |d| {
                    d.hover(|s| s.bg(rgb(0xe3eaf3)).text_color(rgb(INK)))
                })
                .focus_visible(|d| d.border_color(rgb(INK)))
                .child(label)
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.navigate(page, i, w, cx);
                    if page == 0 {
                        w.focus(&this.quick_focus[i], cx);
                    }
                }));
            tabs = tabs.child(tab);
        }
        div().flex().mb(px(16.)).child(tabs)
    }

    pub(super) fn quick_page(&self, w: &Window, cx: &mut Context<Self>) -> Div {
        let width = crate::window_frame::breakpoint_width(w);
        let sidebar = if self.narrow_sidebar(w) {
            px(188.)
        } else {
            px(224.)
        };
        let narrow = width - sidebar - px(48.) < px(platform_win::locale::pick(560., 720., 560.));
        let shortcuts = self.tab == SHORTCUTS_TAB;
        let mut list = div()
            .flex()
            .flex_col()
            .gap(px(if general::compact() { 5. } else { 10. }));
        for (tab, (cmd, label, detail, mark)) in quick_commands() {
            if !shortcuts && self.tab != tab {
                continue;
            }
            let mark = div()
                .w(px(26.))
                .flex_none()
                .font_family("Segoe Fluent Icons")
                .text_size(px(22.))
                .text_color(rgb(0x455d76))
                .group_hover("quick-row", |d| d.text_color(rgb(ACCENT)))
                .child(mark);
            let mut row = div()
                .group("quick-row")
                .flex_none()
                .min_h(px(if general::compact() { 38. } else { 48. }))
                .flex()
                .items_center()
                .gap(px(8.))
                .py(px(5.))
                .px(px(10.))
                .border_1()
                .rounded(general::radius())
                .border_color(rgb(LINE))
                .bg(self.general.surface(0xffffff))
                .text_size(px(14.))
                .hover(|s| s.bg(rgb(0xf2f6fb)).border_color(rgb(0xcdd8e5)));
            row = self.spot(label, row);
            let (label, detail) = (tr(label), tr(detail));
            if shortcuts {
                row = row.child(mark).child(div().flex_1().min_w_0().child(label));
            } else {
                let labels = div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .when(narrow, |d| d.flex_col().gap(px(2.)))
                    .when(!narrow, |d| d.items_baseline().gap(px(10.)))
                    .child(div().flex_none().child(label))
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(detail),
                    );
                let launch = div()
                    .id(("home-action", cmd))
                    .role(Role::Button)
                    .aria_label(format!("{label} · {detail}"))
                    .tab_index(0)
                    .flex_1()
                    .min_w_0()
                    .min_h(px(30.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .py(px(4.))
                    .px(px(6.))
                    .rounded(px(10.))
                    .cursor_pointer()
                    .hover(|v| v.bg(rgb(0xe5edf7)))
                    .focus_visible(|d| d.border_2().border_color(rgb(INK)))
                    .child(mark)
                    .child(labels)
                    .on_click(cx.listener(move |this, _, w, cx| match cmd {
                        REGION_DELAY => this.ask_delay(w, cx),
                        OPEN_GALLERY => this.navigate(6, 0, w, cx),
                        EXPLAIN_CLIPBOARD => this.explain_clipboard(w, cx),
                        TOGGLE_PROXY => this.toggle_bridge(w, cx),
                        _ => this.send(cmd, w, cx),
                    }));
                row = row.child(launch);
            }
            let shortcut = self
                .shortcut(cmd, cx)
                .tab_index(0)
                .rounded(px(10.))
                .font_family("Cascadia Mono")
                .focus_visible(|d| d.border_color(rgb(INK)));
            list = list.child(row.child(shortcut));
        }
        let description = if shortcuts {
            "点击右侧按键框后录入组合键（输入法组合键等无效按键会被忽略），右键可清除。红色警告表示快捷键冲突或不可用。"
        } else {
            "统一管理截图、剪贴板历史、划词和桌面工具。"
        };
        div()
            .w_full()
            .mb(px(22.))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(rgb(MUTED))
                    .mb(px(20.))
                    .child(tr(description)),
            )
            .child(self.page_tabs(&TABS, cx))
            .child(
                div()
                    .mb(px(12.))
                    .text_size(px(17.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr(TABS[self.tab])),
            )
            .child(list)
    }
}
