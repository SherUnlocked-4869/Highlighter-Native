use super::*;
use highlighter_host::settings::{self as prefs, Appearance, Switch};
use platform_win::locale::{self, Language};
use std::cell::Cell;
use crate::tones::{Tones, high_contrast};
mod display;
mod skin;
mod style;

const THEMES: [&str; 3] = ["跟随系统", "浅色", "深色"];
const MODULES: [(Switch, &str, &str); 3] = [
    (
        prefs::OCR,
        "启用文字识别",
        "截图文字提取、二维码扫描、表格和剪贴板图片识别。",
    ),
    (prefs::TRANSLATION, "启用翻译", "截图 OCR 翻译、图片翻译和划词翻译。"),
    (
        prefs::AI,
        "启用 AI",
        "划词解释、追问、自定义 AI、待办分析、图片理解和图片翻译。",
    ),
];

// The home UI runs in its own GPUI process. All of its subviews use this
// snapshot, including menus drawn after the parent has returned from render.
thread_local! {
    static PALETTE: Cell<Option<(Appearance, bool, style::Overrides, Tones)>> = const { Cell::new(None) };
}
pub(super) fn apply(theme: Appearance, w: &Window) {
    // Other processes share the native theme, not the home style sheet.
    apply_with_style(theme, w, style::Sheet::default());
}
fn apply_with_style(mut theme: Appearance, w: &Window, sheet: style::Sheet) {
    let dark = theme.dark(|| matches!(
        w.appearance(),
        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
    ));
    let overrides = if high_contrast() { style::Overrides::default() } else { sheet.theme(dark) };
    theme.accent = overrides.accent.unwrap_or(theme.accent);
    theme.radius = overrides.radius.unwrap_or(theme.radius);
    PALETTE.set(Some((theme, dark, overrides, crate::tones::resolve(dark, theme.accent))));
}
pub(crate) fn compact() -> bool {
    PALETTE.get().is_some_and(|(a, ..)| a.compact)
}
pub(super) fn is_dark() -> bool {
    PALETTE.get().is_some_and(|(_, dark, ..)| dark)
}
pub(super) fn radius() -> gpui::Pixels {
    px(PALETTE.get().map_or(13, |(a, ..)| a.radius) as f32)
}
fn luma(c: u32) -> u32 {
    ((c >> 16) * 299 + ((c >> 8) & 255) * 587 + (c & 255) * 114) / 1000
}
pub(crate) fn colors() -> Tones {
    PALETTE.get().map(|(_, _, _, tones)| tones)
        .unwrap_or_else(|| crate::tones::resolve(false, 0x155fb0))
}

pub(crate) fn edge(radius_px: f32) -> gpui::Pixels {
    radius().min(px(radius_px))
}

pub(crate) fn workspace_radius() -> gpui::Pixels {
    edge(12.)
}

/// Leave the window furniture on a single plane. No backdrop capture or blur.
pub(crate) fn backdrop() -> gpui::Background {
    let base = rgb(0xeef3f9);
    if high_contrast() || PALETTE.get().is_some_and(|(_, _, css, _)| css.color(0xeef3f9).is_some()) {
        return base.into();
    }
    let (cold, warm) = if is_dark() { (0x252b3c, 0x382c30) } else { (0xe2eafa, 0xf8e8df) };
    let tint = gpui::rgb(colors().primary).alpha(if is_dark() { 0.09 } else { 0.065 });
    gpui::linear_gradient(142.,
        gpui::linear_color_stop(gpui::rgb(cold).blend(tint), 0.),
        gpui::linear_color_stop(gpui::rgb(warm), 1.))
}

/// Stable color families describe tools. The user's accent still owns
/// selection and focus, and selected Windows contrast colors take priority.
pub(crate) fn tool_ink(index: usize) -> gpui::Rgba {
    const LIGHT: [u32; 6] = [0x1668c3, 0x007e80, 0x7750c5, 0xb45c11, 0xc03e68, 0x18824f];
    const DARK: [u32; 6] = [0x80baff, 0x5bd9d0, 0xc2a7ff, 0xffb677, 0xff95b4, 0x6bd9a5];
    if high_contrast() { return gpui::rgb(colors().ink); }
    let palette = if is_dark() { DARK } else { LIGHT };
    gpui::rgb(palette[index % palette.len()])
}

pub(super) fn rgb(c: u32) -> gpui::Rgba {
    let Some((_, dark, overrides, t)) = PALETTE.get() else {
        return gpui::rgb(c);
    };
    if let Some(value) = overrides.color(c) { return gpui::rgb(value); }
    // Compatibility for existing screens and skin selectors. Use named tones
    // in new code, especially where foreground and fill used to share a key.
    let color = match c {
        0xf7f9fc => t.canvas,
        0xeef3f9 => t.rail,
        0xffffff | 0xfcfdff | 0xfafcfe => t.surface,
        0xf2f6fb | 0xeff3f8 | 0xeaf0f7 | 0xf3f6fa | 0xf4f7fa => t.raised,
        0x152d47 | 0x20344a | 0x244362 | 0x244363 => t.ink,
        0x637486 | 0x647487 | 0x486783 | 0x445972 | 0x455d76 | 0x7c899a => t.secondary,
        0xdfe5ec | 0xe0e6ee | 0xd8e1eb | 0xd7e1ec | 0xd3dfec | 0xd9e2ee => t.divider,
        0x899aaa | 0xb7c3d2 => t.outline,
        0x155fb0 | 0x1759ae | 0x1d63b4 | 0x1b62b0 => t.primary,
        0x104f95 => t.emphasis(false),
        // A search spotlight contains mixed controls with their own foregrounds.
        // Use its outline alone when Windows supplies the contrast colors.
        0xe5f1ff if high_contrast() => t.surface,
        0xe0ecfa | 0xe5f1ff => t.selected,
        0xe3edf7 | 0xe3edf9 | 0xe8f1fb | 0xe2e9f2 | 0xf2f7ff => t.hover,
        0xb42318 | 0xb72d28 | 0xac4240 | 0xad3635 | 0xad342f => t.danger,
        0xffedea | 0xffedeb => t.danger_soft,
        0x36865e => t.success,
        0xc17e21 => t.warning,
        _ if high_contrast() => if luma(c) > 190 { t.surface } else { t.ink },
        _ if !dark => c,
        _ => match luma(c) {
            238.. => t.raised,
            190.. => t.divider,
            144.. => t.outline,
            84.. => t.secondary,
            _ => t.ink,
        },
    };
    gpui::rgb(color)
}

pub(super) fn on_accent() -> gpui::Rgba {
    gpui::rgb(colors().on_primary)
}

pub(super) struct General {
    pub(super) appearance: Appearance,
    pub(super) scroll: gpui::ScrollHandle,
    start: bool,
    tray: bool,
    log: bool,
    reduce_motion: bool,
    modules: [bool; 3],
    tracks: [controls::RangeSlider; 2],
    dragging: Option<Slider>,
    skin: skin::Skin,
    style: style::Style,
}
impl General {
    #[cfg(all(test, todo_view_tests))]
    pub(super) fn synthetic(w: &mut Window, cx: &mut Context<Home>) -> Self {
        Self {
            appearance: Appearance { theme: 1, accent: 0x155fb0, radius: 12, compact: false },
            scroll: Default::default(),
            start: false,
            tray: true,
            log: false,
            reduce_motion: true,
            modules: [true; 3],
            tracks: [
                controls::RangeSlider::new("圆角", 0, 20),
                controls::RangeSlider::new("皮肤透明度", 0, 100),
            ],
            dragging: None,
            skin: skin::Skin::synthetic(w, cx),
            style: style::Style::synthetic(w, cx),
        }
    }

    pub(super) fn apply(&self, w: &Window) {
        apply_with_style(self.appearance, w, self.style.sheet);
    }
    pub(super) fn ocr_enabled(&self) -> bool {
        self.modules[0]
    }

    pub(super) fn prepare() -> impl FnOnce(&mut Window, &mut Context<Home>) -> Self {
        let appearance = Appearance::load();
        let start = prefs::auto_start();
        let tray = prefs::enabled(prefs::TRAY);
        let log = prefs::enabled(prefs::LOG);
        let reduce_motion = prefs::enabled(prefs::REDUCE_MOTION);
        let modules = MODULES.map(|(key, _, _)| prefs::enabled(key));
        let skin = skin::Skin::prepare();
        let style = style::Style::prepare();
        move |w, cx| Self {
            appearance,
            scroll: Default::default(),
            start,
            tray,
            log,
            reduce_motion,
            modules,
            tracks: [
                controls::RangeSlider::new("圆角", 0, 20),
                controls::RangeSlider::new("皮肤透明度", 0, 100),
            ],
            dragging: None,
            skin: skin(w, cx),
            style: style(w, cx),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Slider {
    Radius,
    Opacity,
}

#[derive(Clone, Copy)]
enum OptionId {
    Compact,
    Start,
    Tray,
    TrayInstant,
    Game,
    Log,
    Module(usize),
}

/// Search and an explicit expansion share the same flag. Never discard the
/// field entity on collapse, including during IME composition.
pub(super) fn advanced_visible(open: bool, saved: &str, draft: &str, error: bool) -> bool {
    open || error || !saved.is_empty() || !draft.is_empty()
}

#[test]
fn advanced_fields_hide_only_pristine_empty_values() {
    assert!(!advanced_visible(false, "", "", false));
    assert!(advanced_visible(true, "", "", false));
    assert!(advanced_visible(false, "", "draft", false));
    assert!(advanced_visible(false, "saved", "", false));
    assert!(advanced_visible(false, "", "", true));
}

pub(super) fn label(name: &'static str, detail: &'static str) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .text_size(px(14.))
        .child(tr(name))
        .when(!detail.is_empty(), |d| d.child(note(detail)))
}
impl Home {
    pub(super) fn tray_warning(&self, cx: &Context<Self>) -> Div {
        use platform_win::locale::pick;
        let pending = self.states & TRAY_PENDING != 0;
        let message = if pending {
            pick("正在恢复托盘图标…", "Restoring the tray icon…", "正在恢復系統匣圖示…")
        } else {
            pick(
                "托盘图标不可用。关闭主窗后可再次启动 Highlighter 找回主窗。",
                "Tray icon unavailable. Launch Highlighter again to reopen this window after closing it.",
                "系統匣圖示無法使用。關閉主視窗後可再次啟動 Highlighter 找回主視窗。",
            )
        };
        let t = colors();
        div().mx(px(16.)).px(px(12.)).py(px(6.)).rounded(edge(6.))
            .flex().items_center().gap_3().bg(gpui::rgb(t.raised)).text_color(gpui::rgb(t.warning))
            .child(div().id("tray-warning").role(Role::Status).flex_1().min_w_0().child(message))
            .when(!pending, |v| v.child(
                action_button("tray-retry", pick("重试", "Retry", "重試").into(), false, true)
                    .on_click(cx.listener(|this, _, w, cx| {
                        let states = Self::request(w, TRAY_RETRY);
                        if states != 0 {
                            this.states = states;
                            this.settings_sync.edited();
                        }
                        this.refresh(w, cx);
                        cx.notify();
                    })),
            ))
    }

    fn preference(&mut self, id: OptionId, on: bool, w: &mut Window, cx: &mut Context<Self>) {
        let ok = match id {
            OptionId::Start => prefs::set_auto_start(on),
            OptionId::Tray | OptionId::TrayInstant | OptionId::Game => {
                let cmd = match (id, on) {
                    (OptionId::Game, true) => GAME_ON,
                    (OptionId::Game, false) => GAME_OFF,
                    (OptionId::TrayInstant, true) => TRAY_INSTANT_ON,
                    (OptionId::TrayInstant, false) => TRAY_INSTANT_OFF,
                    (_, true) => TRAY_ON,
                    _ => TRAY_OFF,
                };
                let result = Self::request(w, cmd);
                let ok = result != 0;
                if ok {
                    self.states = result;
                    self.settings_sync.edited();
                }
                self.refresh(w, cx);
                ok
            }
            OptionId::Compact => prefs::set(prefs::COMPACT, on),
            OptionId::Log => prefs::set(prefs::LOG, on),
            OptionId::Module(index) => prefs::set(MODULES[index].0, on),
        };
        self.message = (!ok).then_some("设置未能保存，请检查程序位置或当前账户权限");
        if ok {
            match id {
                OptionId::Start => self.general.start = on,
                OptionId::Tray => self.general.tray = on,
                OptionId::Game | OptionId::TrayInstant => (),
                OptionId::Compact => self.general.appearance.compact = on,
                OptionId::Log => self.general.log = on,
                OptionId::Module(index) => {
                    self.general.modules[index] = on;
                    if index == 0 {
                        self.notify_ocr_change(w);
                        if on {
                            self.refresh_ocr_languages(w, cx);
                        } else {
                            self.capture_form.ocr.pending_hit = None;
                        }
                    }
                }
            }
        }
        cx.notify();
    }

    fn toggle_row(
        &self,
        id: OptionId,
        name: &'static str,
        detail: &'static str,
        on: bool,
        cx: &Context<Self>,
    ) -> Div {
        let row = self.spot(name, row()).child(label(name, detail));
        if self.states == 0 && matches!(id, OptionId::TrayInstant | OptionId::Game) {
            return row.child(self.pending_switch(name));
        }
        row.child(
            switch(name, name, on)
                .tab_index(0)
                .on_click(cx.listener(move |this, _, w, cx| this.preference(id, !on, w, cx))),
        )
    }
    fn preview_style_value(&mut self, id: Slider, value: u32) {
        match id {
            Slider::Radius => self.general.appearance.radius = value,
            Slider::Opacity => self.general.skin.opacity = value,
        }
    }
    fn drag_style(&mut self, id: Slider, x: gpui::Pixels, cx: &mut Context<Self>) {
        if let Some(value) = self.general.tracks[id as usize].value_at(x) {
            self.preview_style_value(id, value);
            cx.notify();
        }
    }
    pub(super) fn save_style_slider(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.general.dragging.take() {
            self.save_style_value(id, w, cx);
        }
    }
    fn save_style_value(&mut self, id: Slider, w: &mut Window, cx: &mut Context<Self>) {
        match id {
            Slider::Radius => {
                if !prefs::set_radius(self.general.appearance.radius) {
                    self.general.appearance = Appearance::load();
                    self.message = Some("无法保存圆角");
                }
            }
            Slider::Opacity => {
                if !prefs::skin::set_opacity(self.general.skin.opacity) {
                    self.general.skin.opacity = prefs::skin::opacity();
                    self.message = Some("无法保存皮肤透明度");
                }
                self.load_skin(w, cx);
            }
        }
        cx.notify();
    }
    fn style_slider(&self, id: Slider, cx: &Context<Self>) -> Stateful<Div> {
        let value = match id {
            Slider::Radius => self.general.appearance.radius,
            Slider::Opacity => self.general.skin.opacity,
        };
        self.general.tracks[id as usize]
            .view(
                ("style-slider", id as usize),
                value,
                true,
                cx.listener(move |this, &next, w, cx| {
                    if this.general.dragging.is_none() {
                        this.preview_style_value(id, next);
                        this.save_style_value(id, w, cx);
                    }
                }),
            )
            .w(px(148.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    this.general.dragging = Some(id);
                    this.drag_style(id, e.position.x, cx);
                }),
            )
            .on_mouse_move(cx.listener(move |this, e: &gpui::MouseMoveEvent, _, cx| {
                if this.general.dragging == Some(id) && e.pressed_button == Some(MouseButton::Left)
                {
                    this.drag_style(id, e.position.x, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, w, cx| this.save_style_slider(w, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, w, cx| this.save_style_slider(w, cx)),
            )
    }

    pub(super) fn general_page(&self, container: Div, cx: &mut Context<Self>) -> Div {
        let language = toolbar::group()
            .child(
                self.spot("界面语言", toolbar::entry(false))
                    .child(icon("\u{e774}"))
                    .child(label("界面语言", ""))
                    .child(self.picker.setting(
                        "interface-language", "界面语言", Language::ALL.map(Language::name),
                        locale::current() as usize, 144., true, cx,
                        |this, index, _, cx| {
                            if prefs::set_language(Language::ALL[index]) {
                                window_frame::broadcast_language();
                                this.message = Some("界面语言已切换");
                                cx.refresh_windows();
                            } else {
                                this.message = Some("无法保存界面语言");
                            }
                            cx.notify();
                        },
                    )),
            )
            .child(
                self.spot("减少动态效果", toolbar::entry(true))
                    .child(icon("\u{e768}"))
                    .child(label("减少动态效果", "减少页面和菜单的过渡动画，不影响录屏和视频播放。"))
                    .child(self.picker.setting(
                        "reduce-motion", "减少动态效果", ["跟随系统", "始终减少"],
                        usize::from(self.general.reduce_motion), 144., true, cx,
                        |this, index, _, cx| {
                            let reduced = index == 1;
                            if prefs::set(prefs::REDUCE_MOTION, reduced) {
                                this.general.reduce_motion = reduced;
                                crate::motion::refresh(cx);
                                window_frame::broadcast_motion();
                                this.message = None;
                            } else {
                                this.message = Some("无法保存动态效果偏好");
                            }
                            cx.notify();
                        },
                    )),
            );
        container
            .child(title("显示").mt(px(0.)))
            .child(self.display_settings(cx))
            .child(self.spot("界面缩放", note("界面缩放随当前屏幕的系统 DPI 自动调整。")))
            .child(title("语言与辅助功能"))
            .child(language)
            .child(title("个性化"))
            .child(self.skin_path_row(cx))
            .child(
                self.spot("皮肤透明度", row())
                    .child(label("皮肤透明度", ""))
                    .child(note(format!("{}%", self.general.skin.opacity)))
                    .child(self.style_slider(Slider::Opacity, cx)),
            )
            .child(self.style_row(cx))
    }

    pub(super) fn startup_page(&self, container: Div, cx: &Context<Self>) -> Div {
        container
            .child(self.toggle_row(
                OptionId::Start,
                "开机自动启动",
                "登录时启动到托盘。禁用托盘时打开主窗口。",
                self.general.start,
                cx,
            ))
            .child(self.toggle_row(
                OptionId::Tray,
                "启用系统托盘",
                "关闭后，关闭主窗口将退出应用。",
                self.general.tray,
                cx,
            ))
            .child(self.toggle_row(
                OptionId::TrayInstant,
                "单击立即截图",
                "开启后不等待双击。打开主界面请用托盘右键菜单。",
                self.states & TRAY_INSTANT_STATE != 0,
                cx,
            ))
            .child(self.toggle_row(
                OptionId::Game,
                "游戏模式",
                "暂停全局快捷键、划词工具以及截图唤出入口。",
                self.states & 128 != 0,
                cx,
            ))
    }

    pub(super) fn log_row(&self, cx: &Context<Self>) -> Div {
        self.toggle_row(
            OptionId::Log,
            "运行日志",
            "仅在本机记录启动、退出、托盘和游戏模式变更。",
            self.general.log,
            cx,
        )
    }

    pub(super) fn module_row(&self, index: usize, cx: &Context<Self>) -> Div {
        let (_, name, detail) = MODULES[index];
        self.toggle_row(OptionId::Module(index), name, detail, self.general.modules[index], cx)
    }
}
