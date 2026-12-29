//! Main-window controls and the quick actions page.
use super::*;
mod capture_art;
use crate::ai;
use highlighter_host::recording as video;
use gpui::{FontWeight, SharedString};

const LINE: u32 = 0xdfe5ec;
const MUTED: u32 = 0x647487;
const INK: u32 = 0x20344a;
const ACCENT: u32 = 0x155fb0;
const WARN: u32 = 0xc17e21;
const OK: u32 = 0x36865e;

#[derive(Default)]
pub(super) struct QuickSync {
    running: bool,
    pending: bool,
    answered: bool,
}

// Send the action named on screen. A tray change between painting a pause
// button and receiving its click must not resume a paused recording.
fn quick_command(cmd: usize, status: &video::Status) -> Option<usize> {
    match (cmd, status.phase) {
        (_, 0 | video::PHASE_STOPPING) => None,
        (RECORD_TOGGLE, _) if status.active() => Some(RECORD_STOP),
        (RECORD_TOGGLE, _) => Some(RECORD_START),
        (RECORD_TOGGLE_PAUSE, video::PHASE_RECORDING) => Some(RECORD_PAUSE),
        (RECORD_TOGGLE_PAUSE, video::PHASE_PAUSED)
            if status.error_code != video::ERROR_WINDOW_MINIMIZED => Some(RECORD_RESUME),
        _ => None,
    }
}

pub(super) enum RailModel {
    Idle,
    Loading,
    Read(Option<String>),
}

impl RailModel {
    fn begin(&mut self) -> bool {
        if !matches!(self, Self::Idle) {
            return false;
        }
        *self = Self::Loading;
        true
    }

    fn finish(&mut self, models_opened: bool, label: Option<String>) -> bool {
        if models_opened || !matches!(self, Self::Loading) {
            return false;
        }
        *self = Self::Read(label);
        true
    }
}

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
                .id(label)
                .debug_selector(|| format!("home-status-{label}"))
                .min_w_0()
                .text_ellipsis()
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(INK))
                .child(value.clone())
                .tooltip(move |_, cx| cx.new(|_| crate::panel_chrome::Tooltip(value.clone())).into()),
        )
}

fn caption_button(close: bool, cx: &Context<Home>) -> Stateful<Div> {
    use crate::panel_chrome::{Caption, caption};
    let (id, action) = if close {
        ("close-home", Caption::Close)
    } else {
        ("minimize", Caption::Minimize)
    };
    caption(id, action)
        .tab_index(0)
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
                div().id("open-nav").debug_selector(|| "open-nav".into()).role(Role::Button).tab_index(0)
                    .aria_label(tr("菜单"))
                    .cursor_pointer().rounded(general::edge(6.)).p(px(6.)).child(icon("\u{e700}"))
                    .border_1().border_color(gpui::transparent_black())
                    .hover(|v| v.bg(rgb(0xe0ecfa)).text_color(gpui::rgb(general::colors().selected_ink)))
                    .focus_visible(|v| v.border_color(rgb(INK)))
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.toggle_drawer(w, cx);
                    }))
            ));
        let start = if let Some((label, Route(page, tab))) = back {
            start.child(control("home-back", label, false).tab_index(0)
                .border_color(rgb(LINE)).gap(px(6.)).child(icon("\u{e72b}").text_size(px(14.)))
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.navigate(page, tab, w, cx);
                    if this.page == page { this.return_to_settings = false; }
                })))
                .child(crate::window_frame::title_region().flex_1().h_full())
        } else {
            start.child(crate::window_frame::title_region().flex_1().h_full().flex().items_center()
                .gap(px(9.)).text_size(px(16.)).font_weight(FontWeight::SEMIBOLD)
                .child(div().size(px(26.)).flex_none().flex().items_center().justify_center()
                    .rounded(general::edge(7.)).bg(gpui::rgb(general::colors().primary))
                    .child(icon("\u{e70f}").text_size(px(16.)).text_color(general::on_accent())))
                .child("Highlighter"))
        };
        div()
            .debug_selector(|| "home-titlebar".into())
            .flex_none().flex().h(px(52.)).items_center()
            .child(start)
            .child(
                div().debug_selector(|| "home-search-box".into()).flex_none().flex().items_center().gap(px(8.))
                    .w(px(if compact { 272. } else { 384. }))
                    .min_h(px(34.)).px(px(10.)).rounded(general::edge(8.))
                    .bg(rgb(0xffffff).alpha(if focused || crate::tones::high_contrast() { 1. } else { 0.70 }))
                    .border_1().border_color(if focused { field_focus_color() } else { rgb(LINE) })
                    .when(focused, |d| d.shadow_sm())
                    .child(icon("\u{e721}").text_size(px(15.)))
                    .child(div().flex_1().min_w_0().child(self.search.clone()))
                    .child(note("Ctrl+K").flex_none().text_size(px(11.)).px(px(5.)).py(px(1.))
                        .rounded(general::edge(4.)).border_1().border_color(rgb(LINE)))
            )
            .child(div().flex_1().flex().h_full()
                .child(crate::window_frame::title_region().flex_1().h_full())
                .child(div().flex_none().flex().items_center().gap(px(2.)).pr(px(10.))
                    .child(caption_button(false, cx))
                    .child(caption_button(true, cx))))
    }

    pub(super) fn status_rail(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        if !matches!(self.page, 0 | 3 | 4) || (self.page == 3 && self.tab == 2) {
            return div();
        }
        let narrow = crate::window_frame::breakpoint_width(w) < px(960.);
        let gap = if narrow { 8. } else { 18. };
        // Once opened, the model page owns the latest successfully saved state.
        // The initial background read only returns a display name.
        let model = if let Some(models) = &self.models {
            models.read(cx).rail_model()
        } else {
            if self.rail_model.begin() {
                let home = cx.entity().downgrade();
                w.on_next_frame(move |_, cx| {
                    let _ = home.update(cx, |home, cx| {
                        if home.models.is_some() {
                            return;
                        }
                        cx.spawn(async move |home, cx| {
                            let label = cx.background_spawn(async {
                                ai::models().ok().map(|settings| assigned_model(&settings))
                            }).await;
                            let _ = home.update(cx, |home, cx| {
                                if home.rail_model.finish(home.models.is_some(), label) {
                                    cx.notify();
                                }
                            });
                        }).detach();
                    });
                });
            }
            match &self.rail_model {
                RailModel::Read(model) => model.clone(),
                _ => Some("读取中…".to_owned()),
            }
        };
        let model = model.unwrap_or_else(|| "读取失败".to_owned());
        let (model, tone) = match model.as_str() {
            "读取中…" => (tr(&model).to_owned(), MUTED),
            "读取失败" | "未配置" => (tr(&model).to_owned(), WARN),
            _ => (model, ACCENT),
        };
        // Host replies carry conflict and availability flags in the high
        // bits. Count saved key chords independent of registration status.
        let configured = self.keys.iter().filter(|&&key| key as u32 != 0).count();
        let readable = self.shortcuts_readable();
        let waiting = !readable && self.settings_sync.reading();
        let keys = if readable {
            platform_win::tr_format!(
                "{configured}/{} 已配置",
                "{configured}/{} set",
                "{configured}/{} 已設定",
                KEY_COMMANDS.len()
            )
        } else if waiting {
            tr("读取中…").to_owned()
        } else {
            tr("读取失败").to_owned()
        };
        let key_tone = if waiting {
            MUTED
        } else if !readable || configured == 0 {
            WARN
        } else {
            OK
        };
        let (engine, engine_tone) = if !self.general.ocr_enabled() {
            ("已关闭", MUTED)
        } else if self.capture_form.ocr.checking {
            ("检查中", MUTED)
        } else {
            match &self.capture_form.ocr.engine {
                ocr::Engine::Unknown | ocr::Engine::Paddle(_)
                    if self.capture_form.ocr.runtime == Some(OCR_FALLBACK) =>
                {
                    ("Windows OCR", WARN)
                }
                ocr::Engine::Unknown if self.capture_form.ocr.runtime == Some(OCR_WARM) => ("PaddleOCR v4", OK),
                ocr::Engine::Unknown => ("本机识字", MUTED),
                ocr::Engine::Paddle(_) => ("PaddleOCR v4", OK),
                ocr::Engine::Windows(Some(names)) if !names.is_empty() => ("Windows OCR", OK),
                ocr::Engine::Windows(_) => ("Windows OCR", WARN),
            }
        };
        div()
            .debug_selector(|| "home-status-rail".into())
            .flex_none()
            .w_full()
            .h(px(34.))
            .px(px(if narrow { 14. } else { 24. }))
            .flex()
            .items_center()
            .overflow_hidden()
            // GPUI clips children to a rectangle. Match the inside of the
            // workspace's one-pixel border when painting the rail itself.
            .rounded_b((general::workspace_radius() - px(1.)).max(px(0.)))
            .bg(self.general.surface(0xfafcfe))
            .border_t_1()
            .border_color(rgb(LINE))
            // The engine, assigned model and key snapshot arrive independently.
            // Only the middle column should grow when the pane itself widens.
            .child(cell("文字识别", tr(engine), engine_tone, gap).flex_none()
                .w(px(platform_win::locale::pick(174., 216., 174.) + gap)))
            .child(cell("模型", model, tone, gap).flex_1())
            .child(cell("快捷键", keys, key_tone, 0.).flex_none().w(px(164.)))
    }

    fn quick_tabs(&self, cx: &Context<Self>) -> Div {
        let mut tabs = div().flex().items_center().gap(px(6.));
        for i in [0, 1, FAVORITES_TAB] {
            let name = TABS[i];
            let active = self.tab == i;
            tabs = tabs.child(
                controls::tab_row(div()).id(("quick-tab", i)).track_focus(&self.quick_focus[i])
                    .debug_selector(move || format!("quick-tab-{i}"))
                    .role(Role::Button).aria_label(tr(name))
                    .aria_toggled(if active { Toggled::True } else { Toggled::False })
                    .flex().flex_col().items_center().justify_center().flex_none()
                    .gap(px(5.)).px(px(11.)).pt(px(5.)).rounded(general::edge(6.))
                    .text_size(px(14.)).font_weight(FontWeight::MEDIUM)
                    .cursor_pointer().border_1().border_color(gpui::transparent_black())
                    .text_color(rgb(if active { INK } else { MUTED }))
                    .hover(|d| d.bg(rgb(0xe3edf7)))
                    .focus_visible(|d| d.border_color(rgb(INK)))
                    .child(tr(name))
                    .child(if active {
                        self.tab_indicator.bar(i, false, field_focus_color())
                    } else { div().h(px(3.)) })
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.navigate(0, i, w, cx);
                        w.focus(&this.quick_focus[i], cx);
                    })),
            );
        }
        tabs
    }

    pub(super) fn sync_quick_recording(
        &mut self, owner: usize, command: Option<usize>, cx: &mut Context<Self>,
    ) {
        if self.quick_sync.running {
            self.quick_sync.pending |= command.is_none();
            return;
        }
        if command == Some(RECORD_START) && self.states & 128 != 0 {
            self.message = Some(refresh::PAUSED_ACTION);
            cx.notify();
            return;
        }
        self.quick_sync.running = true;
        if command.is_some() {
            self.message = None;
        }
        cx.notify();
        cx.spawn(async move |home, cx| {
            let (ok, status) = cx.background_spawn(async move {
                let send = |id| Self::request_from(owner as HWND, id);
                let ok = command.is_none_or(|id| send(id) != 0);
                (ok, video::unpack(send(RECORD_STATUS)))
            }).await;
            let _ = home.update(cx, |home, cx| {
                home.quick_sync.running = false;
                let again = std::mem::take(&mut home.quick_sync.pending);
                if !home.shows_recording() { return; }
                if !ok && home.message.is_none() {
                    home.message = Some("录制状态不可用");
                }
                if again {
                    home.sync_quick_recording(owner, None, cx);
                } else {
                    home.quick_recording = status;
                    home.quick_sync.answered = true;
                    cx.notify();
                }
            });
        }).detach();
    }

    pub(super) fn desktop_status(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.shows_recording() && let Some(owner) = handle(w) {
            self.sync_quick_recording(owner as usize, None, cx);
        }
        if self.shows_proxy() {
            self.show_bridge(w, cx);
        }
    }

    pub(super) fn pause_available(&self) -> bool {
        matches!(self.quick_recording.phase, video::PHASE_RECORDING | video::PHASE_PAUSED)
    }

    #[cfg(all(test, todo_view_tests))]
    pub(super) fn synthetic_recording_action(&mut self, answered: bool, running: bool) -> (&'static str, bool) {
        self.quick_sync.answered = answered;
        self.quick_sync.running = running;
        self.quick_action(RECORD_TOGGLE, "录屏")
    }

    fn quick_action(&self, cmd: usize, name: &'static str) -> (&'static str, bool) {
        let status = &self.quick_recording;
        match cmd {
            RECORD_TOGGLE => match status.phase {
                0 if self.quick_sync.running && !self.quick_sync.answered => ("正在读取…", false),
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

    fn quick_row(&self, command: QuickCommand, tile: bool, cx: &mut Context<Self>) -> Div {
        let (cmd, name, detail, mark) = command;
        let shortcuts = self.tab == SHORTCUTS_TAB;
        let (caption, enabled) = self.quick_action(cmd, name);
        let label = tr(if shortcuts { name } else { caption });
        let color = general::tool_ink(match cmd {
            REGION_FULL | REGION_OCR | REGION_COPY | LOCAL_SEARCH | FULL_SCREEN_DRAW => 1,
            REGION_FOCUS | REGION_TRANSLATE | REGION_PIN | EXPLAIN_CLIPBOARD | TOGGLE_PINS => 2,
            REGION_DELAY | REGION_FAST | CLIPBOARD | OPEN_PICTURES | TOGGLE_PROXY => 3,
            REGION_LONG | REGION_QR | REGION_IMAGE_TRANSLATE | RECORD_TOGGLE | RECORD_TOGGLE_PAUSE => 4,
            REGION_TABLE | REGION_SAVE_AS | OPEN_GALLERY => 5,
            _ => 0,
        });
        let compact = general::compact();
        let pointer = ("action", cmd);
        let pointed = self.pointed == Some(pointer);
        let illustrated = tile && self.tab == 0;
        let size = if tile { 42. } else if shortcuts || compact { 28. } else { 32. };
        let mut symbol = div().flex_none().flex().items_center().justify_center()
            .size(px(size)).rounded(general::edge(if tile { 12. } else { 8. }))
            .child(if illustrated {
                capture_art::draw(cmd, color, pointed)
            } else {
                icon(mark).text_size(px(if tile { 23. } else { 17. })).text_color(color)
            });
        if !crate::tones::high_contrast() {
            symbol = symbol.bg(color.alpha(if general::is_dark() { 0.16 } else { 0.095 }));
        }
        let mut row = controls::tab_row(div()).flex().items_center().gap(px(5.)).min_w_0().rounded(general::edge(8.))
            .text_size(px(14.)).when(tile, |d| d.flex_1().flex_col().pb(px(9.)))
            .when(!tile, |d| d.w_full().flex_none().px(px(5.)).py(px(3.))
                .min_h(px(if shortcuts || compact { 46. } else { 64. })));
        if shortcuts {
            row = row.child(symbol).child(div().flex_1().min_w_0().pl(px(5.)).child(label))
                .children(self.shortcut_problem(cmd, cx));
        } else {
            let mut launch = div().id(("home-action", cmd)).role(Role::Button)
                .aria_label(format!("{label} · {}", tr(detail)))
                .flex_1().min_w_0().flex().items_center().gap(px(if tile { 7. } else { 10. }))
                .px(px(6.)).py(px(if tile { 10. } else { 5. })).rounded(general::edge(7.))
                .when(tile, |d| d.flex_col().w_full().min_h(px(90.)).justify_center().text_center())
                .border_1().border_color(gpui::transparent_black())
                .child(motion::lift(symbol, pointed && !illustrated, if tile { 4. } else { 2.5 }))
                .child(div().min_w_0().font_weight(FontWeight::MEDIUM).child(label)
                    .when(!tile, |d| {
                        let hint = if cmd == RECORD_TOGGLE_PAUSE && !enabled {
                            if self.quick_recording.phase == video::PHASE_PAUSED { "请先还原录制窗口" }
                            else { "录制中可用" }
                        } else { detail };
                        d.flex_1().child(note(hint).font_weight(FontWeight::NORMAL).text_size(px(12.)))
                    }));
            if enabled && !(self.quick_sync.running && matches!(cmd, RECORD_TOGGLE | RECORD_TOGGLE_PAUSE)) {
                launch = self.track_pointer(launch, pointer, cx)
                    .tab_index(0).cursor_pointer()
                    .hover(move |v| v.bg(if crate::tones::high_contrast() { rgb(0xe3edf7) } else { color.alpha(0.075) }))
                    .active(|v| v.bg(gpui::rgb(general::colors().pressed)))
                    .focus_visible(|d| d.border_color(rgb(INK)))
                    .on_click(cx.listener(move |this, _, w, cx| match cmd {
                        REGION_DELAY => this.ask_delay(w, cx),
                        OPEN_GALLERY => this.navigate(6, 0, w, cx),
                        EXPLAIN_CLIPBOARD => this.explain_clipboard(w, cx),
                        TOGGLE_PROXY => this.toggle_bridge(w, cx),
                        RECORD_TOGGLE | RECORD_TOGGLE_PAUSE => {
                            let Some(owner) = handle(w) else { return };
                            if this.quick_action(cmd, name) == (caption, true)
                                && let Some(command) = quick_command(cmd, &this.quick_recording)
                            {
                                this.cancel_recording(w);
                                this.sync_quick_recording(owner as usize, Some(command), cx);
                            }
                        }
                        _ => this.send(cmd, w, cx),
                    }));
            } else {
                launch = launch.cursor_default().text_color(rgb(MUTED));
            }
            #[cfg(all(test, todo_view_tests))]
            let launch = fixture::track(launch, format!("quick-{cmd}"));
            // The key is a label. A secondary click only navigates, including
            // for disabled commands. Recording is exclusive to Shortcut settings.
            let row = row.on_mouse_down(MouseButton::Right, cx.listener(move |this, _, w, cx| {
                cx.stop_propagation();
                w.prevent_default();
                this.open_hit(0, SHORTCUTS_TAB, name, w, cx);
            }));
            return self.spot(name, if self.tab == FAVORITES_TAB {
                row.child(launch.child(self.favorite_key(cmd, false)))
            } else {
                row.child(launch).child(self.favorite_key(cmd, tile))
            });
        }
        // This is the only page with editable shortcut fields.
        self.spot(name, row.child(self.shortcut(cmd, cx).when(self.shortcuts_readable(), |d| d.tab_index(0))
            .font_family("Cascadia Mono").focus_visible(|d| d.border_color(rgb(INK)))))
    }

    pub(super) fn quick_group(&self, heading: &'static str, rows: &[QuickCommand], tile: bool, cx: &mut Context<Self>) -> Div {
        let mut card = div().w_full().flex().p(px(4.)).bg(self.general.surface(0xffffff))
            .when(!tile, |d| d.flex_col())
            .rounded(general::edge(12.)).border_1().border_color(rgb(LINE));
        for (i, &command) in rows.iter().enumerate() {
            if i > 0 {
                card = card.child(if tile {
                    div().w(px(1.)).flex_none().my(px(14.)).bg(rgb(LINE))
                } else {
                    div().h(px(1.)).flex_none().mx(px(10.)).bg(rgb(LINE))
                });
            }
            card = card.child(self.quick_row(command, tile, cx));
        }
        div().flex_1().min_w_0()
            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD)
                .ml(px(3.)).mb(px(7.)).child(tr(heading)))
            .child(card)
    }

    pub(super) fn quick_page(&self, w: &Window, cx: &mut Context<Self>) -> Div {
        let width = f32::from(crate::window_frame::breakpoint_width(w));
        let available = width - navigation::sidebar_width(width) - 48.;
        let wide = available >= platform_win::locale::pick(706., 885., 706.);
        let shortcuts = self.tab == SHORTCUTS_TAB;
        let mut page = div().w_full().flex().flex_col().gap(px(if general::compact() { 10. } else { 16. }));
        if self.tab == FAVORITES_TAB {
            return self.favorites_page(page, self.quick_tabs(cx), cx);
        }
        if shortcuts {
            let (filters, rows) = self.shortcut_filters(cx);
            page = page.child(filters).child(note(platform_win::locale::pick(
                "单击键框录入组合键，右键清除。红色标记同键、格式无效、注册或保存失败。",
                "Click a key field to record, right-click to clear. Red marks shared, invalid, unregistered or unsaved shortcuts.",
                "按一下按鍵框錄製組合鍵，按右鍵清除。紅色標記同鍵、格式無效、註冊或儲存失敗。",
            )));
            if let Some(rows) = rows {
                if rows.is_empty() {
                    return page;
                }
                return page.child(self.quick_group("快捷键", &rows, false, cx).flex_none());
            }
        } else {
            page = page.child(div().flex().flex_wrap().items_center().justify_between().gap(px(6.))
                .child(self.quick_tabs(cx))
                .when_some(self.bridge_stop_enabled().filter(|_| self.tab == 1), |d, enabled| {
                    d.child(action_button("stop-active-proxy", tr("停止翻译代理").into(), false, enabled)
                        .when(enabled, |b| b.on_click(cx.listener(|home, _, _, cx| home.stop_active_bridge(cx)))))
                })
                .child(note("单击执行，右键前往快捷键设置。红色键位表示冲突或暂停。").text_size(px(12.))));
        }
        for (tab, labels) in [
            ["范围", "识别", "输出"],
            ["查找", "贴图与画布", "录屏"],
        ].into_iter().enumerate() {
            if !shortcuts && tab != self.tab { continue; }
            let (scope, rest) = QUICK_GROUPS[tab].split_at(5);
            let (tools, output) = rest.split_at(if tab == 0 { 5 } else { 4 });
            if shortcuts { page = page.child(title(TABS[tab])); }
            let band = !shortcuts && available >= platform_win::locale::pick(625., 820., 625.);
            page = page.child(self.quick_group(labels[0], scope, band, cx).flex_none());
            let left = self.quick_group(labels[1], tools, false, cx);
            let right = if tab == 1 {
                let (recording, proxy) = output.split_at(2);
                let recording = if shortcuts || self.pause_available() {
                    recording
                } else {
                    &recording[..1]
                };
                div().flex_1().min_w_0().flex().flex_col().gap(px(12.))
                    .child(self.quick_group(labels[2], recording, false, cx).flex_none())
                    .when(!shortcuts && !self.pause_available()
                        && self.highlight.as_ref().is_some_and(|h| h.matches(&["暂停/继续录制"])),
                        |d| d.child(self.spot("暂停/继续录制", note("录制中可用"))))
                    .when(shortcuts, |d| d.child(self.quick_group("翻译代理", proxy, false, cx).flex_none()))
            } else {
                self.quick_group(labels[2], output, false, cx)
            };
            page = if wide {
                page.child(div().flex().items_start().gap(px(14.)).child(left).child(right))
            } else {
                page.child(left.flex_none()).child(right.flex_none())
            };
        }
        if shortcuts {
            page = page.child(self.quick_group("划词工具", QUICK_GROUPS[SHORTCUTS_TAB], false, cx).flex_none());
        }
        page
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_label_reads_once_and_never_replaces_a_saved_model() {
        let mut state = RailModel::Idle;
        assert!(state.begin());
        assert!(!state.begin());
        assert!(!state.finish(true, Some("old".into())));
        assert!(!matches!(state, RailModel::Read(_)));
        let mut state = RailModel::Idle;
        assert!(state.begin());
        assert!(state.finish(false, None));
        assert!(!state.begin());
        assert!(!state.finish(false, Some("late".into())));
        assert!(matches!(state, RailModel::Read(None)));
    }

    #[test]
    fn recording_buttons_request_only_the_visible_action() {
        let mut status = video::Status::default();
        assert_eq!(quick_command(RECORD_TOGGLE, &status), None);
        status.phase = video::PHASE_IDLE;
        assert_eq!(quick_command(RECORD_TOGGLE, &status), Some(RECORD_START));
        status.phase = video::PHASE_STARTING;
        assert_eq!(quick_command(RECORD_TOGGLE, &status), Some(RECORD_STOP));
        assert_eq!(quick_command(RECORD_TOGGLE_PAUSE, &status), None);
        status.phase = video::PHASE_RECORDING;
        assert_eq!(quick_command(RECORD_TOGGLE_PAUSE, &status), Some(RECORD_PAUSE));
        status.phase = video::PHASE_PAUSED;
        assert_eq!(quick_command(RECORD_TOGGLE_PAUSE, &status), Some(RECORD_RESUME));
        status.error_code = video::ERROR_WINDOW_MINIMIZED;
        assert_eq!(quick_command(RECORD_TOGGLE_PAUSE, &status), None);
        assert_eq!(quick_command(RECORD_TOGGLE, &status), Some(RECORD_STOP));
        status.phase = video::PHASE_STOPPING;
        assert_eq!(quick_command(RECORD_TOGGLE, &status), None);
    }
}
