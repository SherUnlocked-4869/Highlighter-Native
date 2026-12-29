//! The proxy configuration and desktop shortcut share the host status.
//! Opening the card asks the host for state only, even for an opted-in user.
use platform_win::locale::tr;
use super::*;
use crate::home::toolbar::{entry, group};
use highlighter_host::proxy::{self, Action, Config, Status};

const PORT: &str = "端口";
const BASE: &str = "上游 API 地址";
const AUTO: &str = "随 Highlighter 启动";
const ADDRESS: &str = "监听地址";
const STATUS: &str = "代理状态";
const COPY: &str = "沉浸式翻译配置";

pub(super) struct Form {
    saved: Config,
    port: Entity<input::TextInput>,
    base: Entity<input::TextInput>,
    status: Option<Status>,
    pending: Option<Action>,
    refresh: bool,
    error: Option<&'static str>,
}

impl Form {
    fn new(w: &mut Window, cx: &mut Context<Home>) -> Self {
        let loaded = Config::load();
        let error = loaded.as_ref().err().copied();
        let saved = loaded.unwrap_or_default();
        let mut field = |name, hint, content| {
            let field = input::field(cx, w, name, hint, 0, content);
            field.update(cx, |f, _| f.compact = true);
            cx.on_blur(&field.focus_handle(cx), w, |home, _, cx| {
                home.save_bridge(None, None, cx);
            })
            .detach();
            field
        };
        Self {
            port: field(PORT, "8080", saved.port.to_string()),
            base: field(
                BASE,
                "https://index-translate.bilibili.com/v1",
                saved.api_base.clone(),
            ),
            saved,
            status: None,
            pending: None,
            refresh: false,
            error,
        }
    }

    fn store(
        &mut self,
        auto: Option<bool>,
        lan: Option<bool>,
        cx: &App,
    ) -> Result<bool, &'static str> {
        let config = Config {
            port: self
                .port
                .read(cx)
                .query()
                .trim()
                .parse::<u16>()
                .ok()
                .filter(|p| *p > 0)
                .ok_or("端口范围为 1 到 65535")?,
            api_base: self.base.read(cx).query().trim().to_owned(),
            auto_start: auto.unwrap_or(self.saved.auto_start),
            lan: lan.unwrap_or(self.saved.lan),
        };
        if config == self.saved {
            return Ok(false);
        }
        config.save(match self.status {
            Some(Status::Running { port, .. }) => Some(port),
            _ => None,
        })?;
        self.saved = config;
        Ok(true)
    }

    fn endpoint(&self) -> String {
        match self.status {
            Some(Status::Running { port, .. }) => format!("http://127.0.0.1:{port}/v1"),
            _ => self.saved.endpoint(),
        }
    }

    fn switching(&self) -> bool {
        matches!(self.pending, Some(Action::Start | Action::Stop | Action::Toggle))
    }
}

impl System {
    pub(in crate::home) fn bridge_field(&self, label: &str) -> Option<&Entity<input::TextInput>> {
        let form = self.bridge.as_ref()?;
        match label {
            PORT => Some(&form.port),
            BASE => Some(&form.base),
            _ => None,
        }
    }
}

impl Home {
    #[cfg(all(test, todo_view_tests))]
    pub(in crate::home) fn synthetic_bridge(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.system.bridge = Some(Form {
            saved: Config::default(),
            port: input::field(cx, w, PORT, "", 0, "8080".into()),
            base: input::field(cx, w, BASE, "", 0, "https://example.invalid".into()),
            status: None, pending: None, refresh: false, error: None,
        });
    }

    #[cfg(all(test, todo_view_tests))]
    pub(in crate::home) fn synthetic_proxy(&mut self, status: Option<Status>, pending: Option<Action>) {
        let form = self.system.bridge.as_mut().unwrap();
        form.status = status;
        form.pending = pending;
    }

    fn ensure_bridge(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.system.bridge.is_none() {
            self.system.bridge = Some(Form::new(w, cx));
            updates::listen(w, proxy::CHANGED, cx, |home, cx| {
                if home.page == PROXY_PAGE || home.shows_proxy() {
                    home.bridge_command(Action::Status, cx);
                }
            });
        }
    }

    // A status poll must not remove a visible Stop button. Keep its slot
    // disabled until the host confirms that stopping is still appropriate.
    pub(in crate::home) fn bridge_stop_enabled(&self) -> Option<bool> {
        let form = self.system.bridge.as_ref()?;
        form.status.is_some_and(Status::running)
            .then_some(form.pending.is_none() && !self.system.pending)
    }

    pub(in crate::home) fn stop_active_bridge(&mut self, cx: &mut Context<Self>) {
        if self.bridge_stop_enabled() == Some(true) {
            // A delayed click on Stop must never turn an idle proxy on again.
            self.bridge_command(Action::Stop, cx);
        }
    }

    pub(in crate::home) fn bridge_action(&self) -> (&'static str, bool) {
        let Some(form) = self.system.bridge.as_ref() else { return ("正在读取…", false) };
        if form.switching() { return ("正在切换…", false); }
        let enabled = form.pending.is_none() && !self.system.pending;
        match form.status {
            Some(Status::Running { .. }) => ("停止翻译代理", enabled),
            Some(Status::Idle) => ("启动翻译代理", enabled),
            Some(Status::Error(_)) => ("翻译代理开关", enabled),
            None => ("正在读取…", false),
        }
    }

    pub(in crate::home) fn toggle_bridge(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.cancel_recording(w);
        if self.states & 128 != 0 {
            self.message = Some("请先在「启动与托盘」或托盘关闭游戏模式");
            cx.notify();
            return;
        }
        self.ensure_bridge(w, cx);
        let action = match self.system.bridge.as_ref().and_then(|form| form.status) {
            Some(Status::Running { .. }) => Action::Stop,
            Some(Status::Idle) => Action::Start,
            _ => Action::Toggle,
        };
        self.bridge_command(action, cx);
    }

    pub(in crate::home) fn show_bridge(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.ensure_bridge(w, cx);
        self.bridge_command(Action::Status, cx);
    }

    fn bridge_command(&mut self, action: Action, cx: &mut Context<Self>) {
        let Some(form) = &mut self.system.bridge else {
            return;
        };
        if form.pending.is_some() {
            if matches!(action, Action::Status) {
                form.refresh = true;
            } else {
                self.message = Some("翻译代理正在切换，请稍后再试");
                cx.notify();
            }
            return;
        }
        form.pending = Some(action);
        cx.notify();
        cx.spawn(async move |home, cx| {
            let status = cx
                .background_spawn(async move { proxy::control(action) })
                .await;
            let _ = home.update(cx, |home, cx| {
                let on_home = home.shows_proxy();
                let Some(form) = &mut home.system.bridge else {
                    return;
                };
                form.pending = None;
                form.status = Some(status);
                let refresh = std::mem::take(&mut form.refresh);
                if on_home && !matches!(action, Action::Status) {
                    if let Status::Error(message) = status {
                        home.message = Some(message);
                    } else {
                        home.message = None;
                        home.receipt.confirm(if status.running() { "翻译代理已启动" } else { "翻译代理已停止" }, cx);
                    }
                }
                if refresh && (home.page == PROXY_PAGE || on_home) {
                    home.bridge_command(Action::Status, cx);
                }
                if home.page == PROXY_PAGE || on_home { cx.notify(); }
            });
        })
        .detach();
    }

    fn save_bridge(
        &mut self,
        auto: Option<bool>,
        lan: Option<bool>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(form) = &mut self.system.bridge else {
            return false;
        };
        let saved = form.store(auto, lan, cx);
        form.error = saved.err();
        if saved.is_err() { self.receipt.clear(); }
        if saved == Ok(true) && self.page == PROXY_PAGE {
            self.message = None;
            self.receipt.confirm("翻译服务设置已保存", cx);
        }
        input::notify_after_edit(cx);
        saved.is_ok()
    }

    fn bridge_address(&mut self, lan: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.system.pending
            || self
                .system
                .bridge
                .as_ref()
                .is_none_or(|f| f.pending.is_some() || f.saved.lan == lan)
        {
            return;
        }
        if !lan {
            self.save_bridge(None, Some(false), cx);
            return;
        }
        let response = w.prompt(gpui::PromptLevel::Warning,
            tr("允许局域网设备访问翻译代理？"),
            Some(tr("0.0.0.0 会监听所有网络接口。代理不校验客户端身份，能连接的设备均可提交请求。仅本机使用时请保留 127.0.0.1。")),
            &[tr("允许局域网访问"), tr("取消")], cx);
        self.system.pending = true;
        cx.spawn(async move |home, cx| {
            let allowed = matches!(response.await, Ok(0));
            let _ = home.update(cx, |home, cx| {
                home.system.pending = false;
                if allowed {
                    home.save_bridge(None, Some(true), cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn bridge_input(
        &self,
        name: &'static str,
        detail: &'static str,
        field: &Entity<input::TextInput>,
        cx: &Context<Self>,
    ) -> Div {
        let input = field.clone();
        self.spot(name, entry(false))
            .child(label(name, detail))
            .child(
                div()
                    .min_w_0()
                    .px_2()
                    .rounded(general::edge(6.))
                    .border_1()
                    .border_color(rgb(0xd7e1ec))
                    .bg(rgb(0xffffff))
                    .when(name == PORT, |d| d.w(px(96.)))
                    .when(name == BASE, |d| d.w(gpui::relative(0.47)))
                    .capture_key_down(cx.listener(move |home, ev: &KeyDownEvent, w, cx| {
                        if ev.keystroke.key == "enter" && !input.read(cx).composing() {
                            w.focus(&home.focus, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(field.clone()),
            )
    }

    pub(super) fn bridge_card(&self, cx: &Context<Self>) -> Div {
        let Some(form) = self.system.bridge.as_ref() else {
            return group();
        };
        let running = form.status.is_some_and(Status::running);
        let busy = form.pending.is_some() || self.system.pending;
        let (state, detail) = match form.status {
            None => ("正在读取…", String::new()),
            Some(Status::Error(reason)) => ("异常", platform_win::locale::tr_error(reason)),
            Some(status) => {
                let mut detail = form.endpoint();
                if matches!(status, Status::Running { lan: true, .. }) {
                    detail.push_str(tr(" · 局域网可访问"));
                }
                (if running { "运行中" } else { "未运行" }, detail)
            }
        };
        let automatic = form.saved.auto_start;
        let lan = form.saved.lan;
        let changed = matches!(form.status, Some(Status::Running { port, lan })
            if port != form.saved.port || lan != form.saved.lan);
        let host_button = |id: &'static str, name: &'static str, all: bool| {
            action_button(id, tr(name).into(), lan == all, !busy)
                .aria_toggled(if lan == all { Toggled::True } else { Toggled::False })
                .on_click(cx.listener(move |home, _, w, cx| home.bridge_address(all, w, cx)))
        };
        group()
            .child(self.spot(STATUS, entry(false))
                .child(div().flex_1().min_w_0().child(tr(STATUS))
                    .child(note(detail).line_height(px(19.)).min_h(px(19.))))
                .child(note(if form.switching() { "正在切换…" } else { state })
                    .text_color(rgb(if matches!(form.status, Some(Status::Error(_))) { 0xb42318 }
                        else if running { 0x15803d } else { 0x637486 })))
                .child(action_button("proxy-toggle",
                    tr(if running { "停止翻译代理" } else { "启动翻译代理" }).into(), !running, !busy)
                    .on_click(cx.listener(move |home, _, _, cx| {
                        if busy { return; }
                        if running {
                            home.bridge_command(Action::Stop, cx);
                        } else if home.save_bridge(None, None, cx) {
                            home.bridge_command(Action::Start, cx);
                        }
                    }))))
            .when(changed, |d| d.child(note("监听地址和端口在重新启动代理后生效，复制配置使用当前端口。")))
            .when_some(form.error, |d, error| d.child(note(error).text_color(rgb(0xb42318))))
            .child(self.spot(AUTO, entry(false))
                .child(label(AUTO, ""))
                .child(switch("proxy-auto", AUTO, automatic).tab_index(0)
                    .on_click(cx.listener(move |home, _, _, cx| {
                        if !home.system.pending { home.save_bridge(Some(!automatic), None, cx); }
                    }))))
            .child(self.bridge_input(PORT, "改动后需同步修改沉浸式翻译的接口地址。", &form.port, cx))
            .child(self.spot(ADDRESS, entry(false))
                .child(label(ADDRESS, "建议使用 127.0.0.1。选择 0.0.0.0 将向局域网开放无鉴权接口。"))
                .child(host_button("proxy-local", "127.0.0.1", false))
                .child(host_button("proxy-lan", "0.0.0.0", true)))
            .child(self.bridge_input(BASE, "保存后，新请求的网页正文和客户端授权信息会发往此地址。留空使用内置云端接口。", &form.base, cx))
            .child(self.spot(COPY, entry(true))
                .child(label(COPY, "复制接口地址、模型名与 API Key 的填写说明。"))
                .child(action_button("proxy-copy", tr("复制配置").into(), false, !busy)
                    .on_click(cx.listener(move |home, _, _, cx| {
                        if busy || !home.save_bridge(None, None, cx) { return; }
                        let Some(form) = &home.system.bridge else { return };
                        let address = form.endpoint();
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(platform_win::tr_format!(
                            "翻译服务：OpenAI 兼容\n接口地址：{address}\n模型：{}\nAPI Key：任意字符串（如 index）\n最大请求频率：3~5",
                            "Translation service: OpenAI compatible\nEndpoint: {address}\nModel: {}\nAPI key: any string (e.g. index)\nMax request rate: 3–5",
                            "翻譯服務：OpenAI 相容\n介面位址：{address}\n模型：{}\nAPI Key：任意字串（如 index）\n最大請求頻率：3~5",
                            proxy::MODEL
                        )));
                        home.message = None;
                        home.receipt.confirm("配置已复制到剪贴板", cx);
                    }))))
    }
}
