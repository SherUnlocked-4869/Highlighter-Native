//! Check the local model files only when opening the recognition settings.
//! The status rail and settings search share the result of that request.
use super::toolbar::{entry, group};
use super::*;
use highlighter_host::{
    local_ocr::{Backend, Options, backend},
    settings::AfterOcr,
};

pub(super) enum Engine {
    Unknown,
    Checking,
    Paddle(Options),
    Windows(Option<Vec<String>>),
}

pub(super) struct Settings {
    pub(super) engine: Engine,
    pub(super) runtime: usize,
    pub(super) pending_hit: Option<&'static str>,
    pub(super) confidence: Entity<input::TextInput>,
    after: AfterOcr,
}

impl Settings {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Home>) -> Self {
        let confidence = input::field(cx, w, "最低置信度", "0–1", 0, String::new());
        confidence.update(cx, |field, _| field.compact = true);
        cx.on_blur(&confidence.focus_handle(cx), w, |home, w, cx| {
            home.edit_confidence(0, w, cx);
        })
        .detach();
        // Keep the status row current without polling or disturbing a
        // partially typed confidence value when the worker starts or expires.
        if let Some(window) = handle(w) {
            let owner = window as usize;
            updates::listen(w, OCR_STATE_CHANGED, cx, move |home, cx| {
                home.capture_form.ocr.runtime = Home::request_from(owner as HWND, OCR_STATUS);
                if matches!(home.page, 0 | 3 | 4) {
                    cx.notify();
                }
            });
        }
        Self {
            engine: Engine::Unknown,
            runtime: Home::request(w, OCR_STATUS),
            pending_hit: None,
            confidence,
            after: AfterOcr::load(),
        }
    }

    fn show_confidence(&self, value: f32, w: &mut Window, cx: &mut Context<Home>) {
        let text = format!("{value:.2}");
        self.confidence.update(cx, |field, cx| {
            if field.query() != text {
                let end = field.query().encode_utf16().count();
                field.replace_text_in_range(Some(0..end), &text, w, cx);
            }
        });
    }
}

// Enumerate installed packs only when the user opens this section. No
// recognition engine, image, or resident worker is needed for this row.
fn installed_languages() -> Option<Vec<String>> {
    use windows::{
        Media::Ocr::OcrEngine,
        Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    };
    struct Runtime;
    impl Drop for Runtime {
        fn drop(&mut self) {
            unsafe { RoUninitialize() }
        }
    }
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED).ok()?;
    }
    let _runtime = Runtime;
    let languages = OcrEngine::AvailableRecognizerLanguages().ok()?;
    let count = languages.Size().ok()?;
    let mut names = Vec::new();
    for i in 0..count {
        let language = languages.GetAt(i).ok()?;
        let name = language
            .DisplayName()
            .or_else(|_| language.LanguageTag())
            .ok()?;
        names.push(name.to_string_lossy());
    }
    Some(names)
}

impl Home {
    pub(super) fn notify_ocr_change(&mut self, w: &Window) {
        if Self::request(w, OCR_CHANGED) == 0 {
            self.message = Some("设置已保存，托盘暂时无响应");
        }
    }

    pub(super) fn refresh_ocr_languages(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.general.ocr_enabled() || matches!(self.capture_form.ocr.engine, Engine::Checking) {
            return;
        }
        // Reopening the active tab can start a new request before blur runs.
        if self
            .capture_form
            .ocr
            .confidence
            .focus_handle(cx)
            .is_focused(w)
        {
            self.edit_confidence(0, w, cx);
        }
        self.capture_form.ocr.engine = Engine::Checking;
        cx.spawn_in(w, async move |home, cx| {
            let engine = cx
                .background_spawn(async {
                    match backend() {
                        Backend::Paddle => Engine::Paddle(Options::load()),
                        Backend::Windows => Engine::Windows(installed_languages()),
                    }
                })
                .await;
            let _ = home.update_in(cx, |home, w, cx| {
                let settings = &mut home.capture_form.ocr;
                settings.engine = engine;
                settings.runtime = Home::request(w, OCR_STATUS);
                if let Engine::Paddle(options) = settings.engine {
                    settings.show_confidence(options.min_confidence, w, cx);
                }
                if let Some(name) = settings.pending_hit.take()
                    && home.page == 3
                    && home.tab == 1
                    && home.focus.is_focused(w)
                {
                    home.highlight_hit(3, 1, name, w, cx);
                }
                if matches!(home.page, 0 | 3 | 4) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn save_ocr_options(&mut self, options: Options, w: &Window, cx: &mut Context<Self>) {
        let Engine::Paddle(previous) = self.capture_form.ocr.engine else {
            return;
        };
        if options == previous {
            return;
        }
        if options.save() {
            self.capture_form.ocr.engine = Engine::Paddle(options);
            self.message = None;
            if previous.hot_start != options.hot_start {
                self.notify_ocr_change(w);
            }
        } else {
            self.message = Some("无法保存文本识别设置");
        }
        cx.notify();
    }

    fn edit_confidence(&mut self, step: i32, w: &mut Window, cx: &mut Context<Self>) {
        let Engine::Paddle(mut options) = self.capture_form.ocr.engine else {
            return;
        };
        let field = self.capture_form.ocr.confidence.read(cx);
        if field.composing() {
            return;
        }
        let n = field
            .query()
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite());
        if let Some(n) = n {
            // Use integer hundredths so repeated steps do not drift.
            let hundredths = (n.clamp(0., 1.) * 100.).round() as i32;
            options.min_confidence = (hundredths + step * 5).clamp(0, 100) as f32 / 100.;
            self.save_ocr_options(options, w, cx);
        } else {
            self.message = Some("最低置信度请输入 0 到 1 之间的数字");
            cx.notify();
        }
        if let Engine::Paddle(saved) = self.capture_form.ocr.engine {
            self.capture_form
                .ocr
                .show_confidence(saved.min_confidence, w, cx);
        }
    }

    fn confidence_row(&self, cx: &Context<Self>) -> Div {
        let step = |id: &'static str, title: &'static str, glyph, delta| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(tr(title))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .w(px(24.))
                .h(px(14.))
                .hover(|d| d.bg(rgb(0xe3edf7)))
                .child(icon(glyph).text_size(px(9.)))
                .on_click(cx.listener(move |home, _, w, cx| home.edit_confidence(delta, w, cx)))
        };
        let input = div()
            .flex()
            .items_center()
            .w(px(108.))
            .flex_none()
            .rounded_md()
            .border_1()
            .border_color(rgb(0xd7e1ec))
            .bg(rgb(0xffffff))
            .overflow_hidden()
            .capture_key_down(cx.listener(|home, event: &KeyDownEvent, w, cx| {
                if home.capture_form.ocr.confidence.read(cx).composing() {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "enter" => w.focus(&home.focus, cx),
                    "up" => home.edit_confidence(1, w, cx),
                    "down" => home.edit_confidence(-1, w, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .px_2()
                    .child(self.capture_form.ocr.confidence.clone()),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .border_l_1()
                    .border_color(rgb(0xd7e1ec))
                    .child(step("confidence-up", "提高最低置信度", "\u{e70e}", 1))
                    .child(step("confidence-down", "降低最低置信度", "\u{e70d}", -1)),
            );
        self.spot("最低置信度", entry(false))
            .child(general::label("最低置信度", "低于该分值的文本块不显示"))
            .child(input)
    }

    fn paddle_rows(&self, options: Options, cx: &Context<Self>) -> Div {
        const MODEL: &str = "PaddleOCR v4 中英移动版";
        let (state, detail, color) = match self.capture_form.ocr.runtime {
            OCR_LOADING => ("加载中", "正在加载截图识别模型", 0x52667b),
            OCR_WARM => ("准备就绪", "截图识别模型已加载", 0x36865e),
            OCR_FALLBACK => (
                "已回退",
                "上次加载或识别失败，截图暂用 Windows OCR。稍后识别时自动重试。",
                0xa15d12,
            ),
            _ => ("可用", "本地模型资源已就绪", 0x36865e),
        };
        let model = control("ocr-model", MODEL, false)
            .aria_label(format!("{} · {}", tr("识别模型"), tr(MODEL)))
            .justify_between()
            .gap_2()
            .child(icon("\u{e70d}").text_size(px(11.)))
            .on_click(cx.listener(|_, _, w, _| {
                let _ = toolbar::choose_setting(&[MODEL], 0, w);
            }));
        let toggle = |name: &'static str, hint: &'static str, on, hot_start| {
            self.spot(name, entry(false))
                .child(general::label(name, hint))
                .child(switch(name, name, on).tab_index(0).on_click(cx.listener(
                    move |home, _, w, cx| {
                        let Engine::Paddle(mut next) = home.capture_form.ocr.engine else {
                            return;
                        };
                        if hot_start {
                            next.hot_start = !next.hot_start;
                        } else {
                            next.detect_angle = !next.detect_angle;
                        }
                        home.save_ocr_options(next, w, cx);
                    },
                )))
        };
        group()
            .child(
                self.spot("识别模型", entry(false))
                    .child(general::label(
                        "识别模型",
                        "本地 PaddleOCR v4，支持简体中文与英文",
                    ))
                    .child(model),
            )
            .child(
                self.spot("运行状态", entry(false))
                    .child(general::label("运行状态", detail))
                    .child(note(state).text_color(rgb(color))),
            )
            .child(toggle(
                "文字方向检测",
                "旋转文字较多时开启，普通截图关闭更快",
                options.detect_angle,
                false,
            ))
            .child(toggle(
                "启动时预热 OCR",
                "关闭后在首次识别时加载 OCR 引擎",
                options.hot_start,
                true,
            ))
            .child(self.confidence_row(cx))
    }

    fn engine_rows(&self, cx: &Context<Self>) -> Div {
        match &self.capture_form.ocr.engine {
            Engine::Unknown | Engine::Checking => group().child(
                self.spot("运行状态", entry(false))
                    .child(general::label("运行状态", "正在检查本地组件"))
                    .child(note("检查中")),
            ),
            Engine::Paddle(options) => self.paddle_rows(*options, cx),
            Engine::Windows(names) => {
                let languages = match names {
                    None => note("无法读取 Windows OCR 语言包"),
                    Some(names) if names.is_empty() => {
                        note("未安装识别语言，请在 Windows 语言选项中安装光学字符识别组件。")
                    }
                    Some(names) => note(format!(
                        "{}　{}",
                        tr("已安装的识别语言"),
                        names.join(platform_win::locale::pick("、", ", ", "、"))
                    )),
                };
                group()
                    .child(
                        self.spot("识别模型", entry(false))
                            .child(general::label(
                                "识别模型",
                                "根据 Windows 首选语言在本机识别。",
                            ))
                            .child(note("Windows OCR")),
                    )
                    .child(
                        self.spot("运行状态", entry(false)).child(
                            general::label(
                                "运行状态",
                                "PaddleOCR 资源不可用，已回退到 Windows OCR。",
                            )
                            .child(languages),
                        ),
                    )
            }
        }
    }

    pub(super) fn ocr_settings(&self, cx: &Context<Self>) -> Div {
        const LABELS: [&str; 3] = ["显示识别结果", "复制全部文本", "复制文本并关闭截图"];
        let current = self.capture_form.ocr.after as usize;
        let select = control("ocr-after-action", LABELS[current], false)
            .aria_label(format!("{} · {}", tr("识别后操作"), tr(LABELS[current])))
            .w(px(176.))
            .justify_between()
            .child(icon("\u{e70d}").text_size(px(11.)))
            .on_click(cx.listener(move |home, _, w, cx| {
                let Some(index) = toolbar::choose_setting(&LABELS, current, w) else {
                    return;
                };
                let mode = AfterOcr::ALL[index];
                if mode.save() {
                    home.capture_form.ocr.after = mode;
                    home.message = None;
                } else {
                    home.message = Some("无法保存识别后操作");
                }
                cx.notify();
            }));
        let after = self
            .spot("识别后操作", entry(true))
            .child(general::label(
                "识别后操作",
                "仅用于新截图的文本识别。复制失败时保留识别结果。",
            ))
            .child(select);
        if self.general.ocr_enabled() {
            return self.engine_rows(cx).child(after);
        }
        let enable = self
            .spot("运行状态", entry(true))
            .child(general::label(
                "OCR 模块已在「通用 · 功能模块」中关闭。",
                "",
            ))
            .child(
                control("ocr-enable", "前往开启", true)
                    .tab_index(0)
                    .on_click(cx.listener(|home, _, w, cx| home.enable_ocr_module(w, cx))),
            );
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .gap(px(16.))
            .child(group().child(enable))
            .child(group().child(after))
    }
}
