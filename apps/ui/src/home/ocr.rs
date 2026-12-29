//! Check the local model files only when opening the recognition settings.
//! The status rail and settings search share the result of that request.
use super::toolbar::{entry, group};
use super::*;
use highlighter_host::{
    local_ocr::{Backend, Options, backend},
    settings::AfterOcr,
};
#[cfg(all(test, todo_view_tests))]
mod fixture;

pub(super) enum Engine {
    Unknown,
    Paddle(Options),
    Windows(Option<Vec<String>>),
}

const INVALID_CONFIDENCE: &str = "最低置信度请输入 0 到 1 之间的数字";
const SAVE_FAILED: &str = "无法保存文本识别设置";

fn confidence(text: &str, step: i32) -> Option<f32> {
    let n = text.trim().parse::<f32>().ok()?;
    if !(0.0..=1.0).contains(&n) {
        return None;
    }
    // The backend stores hundredths. Clamp only an intentional arrow step.
    let hundredths = (n * 100.).round() as i32;
    Some((hundredths + step * 5).clamp(0, 100) as f32 / 100.)
}

pub(super) struct Settings {
    pub(super) engine: Engine,
    pub(super) checking: bool,
    // No reply yet is distinct from a failed request (zero) and OCR_IDLE.
    pub(super) runtime: Option<usize>,
    runtime_read: RuntimeRead,
    pub(super) pending_hit: Option<&'static str>,
    pub(super) confidence: Entity<input::TextInput>,
    confidence_error: Option<&'static str>,
    store: fn(Options) -> bool,
    after: AfterOcr,
}

#[derive(Default, PartialEq, Eq)]
enum RuntimeRead {
    #[default]
    Idle,
    Reading,
    Superseded,
}

impl Settings {
    #[cfg(all(test, todo_view_tests))]
    pub(super) fn synthetic(w: &mut Window, cx: &mut Context<Home>) -> Self {
        Self {
            engine: Engine::Windows(Some(vec!["Test".into()])),
            checking: false,
            runtime: None,
            runtime_read: RuntimeRead::Idle,
            pending_hit: None,
            confidence: Self::editor(w, cx),
            confidence_error: None,
            store: |_| panic!("unexpected OCR settings write"),
            after: AfterOcr::Show,
        }
    }

    fn editor(w: &mut Window, cx: &mut Context<Home>) -> Entity<input::TextInput> {
        let field = input::field(cx, w, "最低置信度", "0–1", 0, String::new());
        field.update(cx, |field, _| field.compact = true);
        cx.on_blur(&field.focus_handle(cx), w, |home, w, cx| {
            home.edit_confidence(0, w, cx);
        })
        .detach();
        cx.observe(&field, |home, field, cx| {
            let settings = &mut home.capture_form.ocr;
            if settings.confidence_error == Some(INVALID_CONFIDENCE)
                && !field.read(cx).composing()
                && confidence(field.read(cx).query(), 0).is_some()
            {
                settings.confidence_error = None;
                cx.notify();
            }
        })
        .detach();
        field
    }

    pub(super) fn new(w: &mut Window, cx: &mut Context<Home>) -> Self {
        let mut settings = Self {
            engine: Engine::Unknown,
            checking: false,
            runtime: None,
            runtime_read: RuntimeRead::Idle,
            pending_hit: None,
            confidence: Self::editor(w, cx),
            confidence_error: None,
            store: Options::save,
            after: AfterOcr::load(),
        };
        // Keep the status row current without polling or disturbing a
        // partially typed confidence value when the worker starts or expires.
        if let Some(window) = handle(w) {
            let owner = window as usize;
            updates::listen(w, OCR_STATE_CHANGED, cx, move |home, cx| {
                home.capture_form.ocr.refresh_runtime(owner, cx);
            });
            settings.refresh_runtime(owner, cx);
        }
        settings
    }

    pub(super) fn refresh_runtime(&mut self, owner: usize, cx: &mut Context<Home>) {
        self.read_runtime(move || Home::request_from(owner as HWND, OCR_STATUS), cx);
    }

    fn read_runtime(
        &mut self,
        read: impl Fn() -> usize + Copy + Send + 'static,
        cx: &mut Context<Home>,
    ) {
        // A slow host must not block the initial scene or keyboard input.
        // Coalesce hints while one read is outstanding. Never publish a
        // superseded answer, even for one frame.
        if self.runtime_read != RuntimeRead::Idle {
            self.runtime_read = RuntimeRead::Superseded;
            return;
        }
        self.runtime_read = RuntimeRead::Reading;
        cx.spawn(async move |home, cx| {
            let runtime = cx.background_spawn(async move { read() }).await;
            let _ = home.update(cx, |home, cx| {
                let settings = &mut home.capture_form.ocr;
                if std::mem::take(&mut settings.runtime_read) == RuntimeRead::Superseded {
                    settings.read_runtime(read, cx);
                    return;
                }
                if settings.runtime != Some(runtime) {
                    settings.runtime = Some(runtime);
                    if matches!(home.page, 0 | 3 | 4) {
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn show_confidence(&self, value: f32, w: &mut Window, cx: &mut Context<Home>) {
        input::sync_text(&self.confidence, &format!("{value:.2}"), w, cx);
    }

    fn options(&self) -> Option<Options> {
        if let Engine::Paddle(options) = self.engine {
            Some(options)
        } else {
            None
        }
    }

    fn finish_check(
        &mut self,
        previous: Option<Options>,
        engine: Engine,
        w: &mut Window,
        cx: &mut Context<Home>,
    ) {
        self.checking = false;
        if let Engine::Paddle(options) = engine {
            // A completed edit takes precedence over an in-flight preferences read.
            if self.options() != previous {
                return;
            }
            if self.confidence_error.is_none()
                && !self.confidence.focus_handle(cx).is_focused(w)
                && !self.confidence.read(cx).composing()
            {
                self.show_confidence(options.min_confidence, w, cx);
            }
        }
        self.engine = engine;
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
        if !self.general.ocr_enabled() || self.capture_form.ocr.checking {
            return;
        }
        // Keep the last rows visible. A focus change commits through the editor's
        // blur callback, so a recheck alone must not commit a partial number.
        let previous = self.capture_form.ocr.options();
        self.capture_form.ocr.checking = true;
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
                settings.finish_check(previous, engine, w, cx);
                if let Some(owner) = handle(w) {
                    settings.refresh_runtime(owner as usize, cx);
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

    fn save_ocr_options(&mut self, options: Options, w: &Window, cx: &mut Context<Self>) -> bool {
        let Some(previous) = self.capture_form.ocr.options() else {
            return false;
        };
        if options == previous {
            return true;
        }
        if !(self.capture_form.ocr.store)(options) {
            self.receipt.clear();
            return false;
        }
        self.capture_form.ocr.engine = Engine::Paddle(options);
        self.message = None;
        if previous.hot_start != options.hot_start {
            self.notify_ocr_change(w);
        }
        self.receipt.confirm("文本识别设置已保存", cx);
        true
    }

    fn edit_confidence(&mut self, step: i32, w: &mut Window, cx: &mut Context<Self>) {
        let Some(mut options) = self.capture_form.ocr.options() else {
            return;
        };
        let field = self.capture_form.ocr.confidence.read(cx);
        if field.composing() {
            return;
        }
        let error = if let Some(value) = confidence(field.query(), step) {
            options.min_confidence = value;
            if self.save_ocr_options(options, w, cx) {
                self.capture_form.ocr.show_confidence(value, w, cx);
                None
            } else {
                Some(SAVE_FAILED)
            }
        } else {
            Some(INVALID_CONFIDENCE)
        };
        self.capture_form.ocr.confidence_error = error;
        if error.is_some() {
            self.receipt.clear();
        }
        input::notify_after_edit(cx);
    }

    fn confidence_row(&self, cx: &Context<Self>) -> Div {
        let error = self.capture_form.ocr.confidence_error;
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
                .tooltip(move |_, cx| {
                    cx.new(|_| crate::panel_chrome::Tooltip(tr(title).into()))
                        .into()
                })
                .on_mouse_down(gpui::MouseButton::Left, |_, w, _| w.prevent_default())
                .hover(|d| d.bg(rgb(0xe3edf7)))
                .child(icon(glyph).text_size(px(9.)))
                .on_click(cx.listener(move |home, _, w, cx| home.edit_confidence(delta, w, cx)))
        };
        let input = div()
            .flex()
            .items_center()
            .w(px(108.))
            .flex_none()
            .rounded(general::edge(6.))
            .border_1()
            .border_color(gpui::rgb(if error.is_some() {
                general::colors().danger
            } else {
                general::colors().divider
            }))
            .bg(rgb(0xffffff))
            .overflow_hidden()
            .capture_key_down(cx.listener(|home, event: &KeyDownEvent, w, cx| {
                if home.capture_form.ocr.confidence.read(cx).composing() {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "enter"
                        if confidence(home.capture_form.ocr.confidence.read(cx).query(), 0)
                            .is_none() =>
                    {
                        home.edit_confidence(0, w, cx)
                    }
                    "enter" => w.focus(&home.focus, cx),
                    "escape" => {
                        let settings = &mut home.capture_form.ocr;
                        if let Some(saved) = settings.options() {
                            settings.show_confidence(saved.min_confidence, w, cx);
                            settings.confidence_error = None;
                            w.focus(&home.focus, cx);
                            cx.notify();
                        }
                    }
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
            .child(
                general::label("最低置信度", "").child(
                    note(error.unwrap_or("低于该分值的文本块不显示"))
                        .id("confidence-hint")
                        .when(error.is_some(), |d| {
                            d.role(Role::Alert)
                                .text_color(gpui::rgb(general::colors().danger))
                                .debug_selector(|| "confidence-error".into())
                        }),
                ),
            )
            .child(input)
    }

    fn paddle_rows(&self, options: Options, cx: &mut Context<Self>) -> Div {
        const MODEL: &str = "PaddleOCR v4 中英移动版";
        let tones = general::colors();
        let (state, detail, color) = match self.capture_form.ocr.runtime {
            None => ("检查中", "正在检查本地组件", tones.secondary),
            Some(OCR_IDLE) => ("可用", "本地模型资源已就绪", tones.success),
            Some(OCR_LOADING) => ("加载中", "正在加载截图识别模型", tones.secondary),
            Some(OCR_WARM) => ("准备就绪", "截图识别模型已加载", tones.success),
            Some(OCR_FALLBACK) => (
                "已回退",
                "上次加载或识别失败，截图暂用 Windows OCR。稍后识别时自动重试。",
                tones.warning,
            ),
            _ => (
                "暂不可用",
                platform_win::locale::pick(
                    "未收到识别状态，重新打开此页可重试",
                    "No OCR status received. Reopen this page to retry.",
                    "未收到辨識狀態，重新開啟此頁可重試",
                ),
                tones.warning,
            ),
        };
        let model = self.picker.setting(
            "ocr-model",
            "识别模型",
            [MODEL],
            0,
            220.,
            true,
            cx,
            |_, _, _, _| {},
        );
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
                        if !home.save_ocr_options(next, w, cx) {
                            home.message = Some(SAVE_FAILED);
                        }
                        cx.notify();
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
            .child(
                self.spot("运行状态", entry(true))
                    .child(general::label("运行状态", detail))
                    .child(note(state).flex_none().text_color(gpui::rgb(color))),
            )
    }

    fn engine_rows(&self, cx: &mut Context<Self>) -> Div {
        match &self.capture_form.ocr.engine {
            Engine::Unknown => group().child(
                self.spot("运行状态", entry(true))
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
                        self.spot("运行状态", entry(true)).child(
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

    pub(super) fn ocr_settings(&self, cx: &mut Context<Self>) -> Div {
        const LABELS: [&str; 3] = ["显示识别结果", "复制全部文本", "复制文本并关闭截图"];
        let current = self.capture_form.ocr.after as usize;
        let select = self.picker.setting(
            "ocr-after-action",
            "识别后操作",
            LABELS,
            current,
            192.,
            true,
            cx,
            |home, index, _, cx| {
                let mode = AfterOcr::ALL[index];
                if mode.save() {
                    home.capture_form.ocr.after = mode;
                    home.message = None;
                } else {
                    home.message = Some("无法保存识别后操作");
                }
                cx.notify();
            },
        );
        let after = self
            .spot("识别后操作", entry(true))
            .id("ocr-after-row")
            .debug_selector(|| "ocr-after-row".into())
            .child(general::label(
                "识别后操作",
                "仅用于新截图的文本识别。复制失败时保留识别结果。",
            ))
            .child(select);
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(group().child(after))
            .child(if self.general.ocr_enabled() {
                self.engine_rows(cx)
            } else {
                self.spot("运行状态", entry(true)).child(general::label(
                    "运行状态",
                    "文字识别已关闭，开启后可配置引擎。",
                ))
            })
    }
}
