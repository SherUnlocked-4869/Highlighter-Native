use super::toolbar::{entry, group};
use super::*;
use highlighter_host::settings::{self as prefs, watermark::Watermark};
use windows_sys::Win32::Foundation::POINT;

pub(super) const SECTIONS: [&str; 3] = ["截图与输出", "文本识别", "固定到屏幕"];

pub(super) struct CaptureForm {
    pub(super) tab: usize,
    languages: Option<String>,
    reading_languages: bool,
    pub(super) fields: [Entity<input::TextInput>; 3],
    date: bool,
    shutter: bool,
    cursor: bool,
    auto_save: bool,
    serial: bool,
    after_ocr: prefs::AfterOcr,
    pin_step: u32,
}
const NAMES: [&str; 3] = ["文件命名模板", "水印文字", "水印不透明度"];

// Enumerate installed packs only when the user opens this section. No
// recognition engine, image, or resident worker is needed for this row.
fn installed_languages() -> Option<String> {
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
    if count == 0 {
        return Some("未安装识别语言，请在 Windows 语言选项中安装光学字符识别组件。".into());
    }
    let mut names = Vec::new();
    for i in 0..count {
        let language = languages.GetAt(i).ok()?;
        let name = language
            .DisplayName()
            .or_else(|_| language.LanguageTag())
            .ok()?;
        names.push(name.to_string_lossy());
    }
    Some(format!("已安装的识别语言　{}", names.join("、")))
}

impl CaptureForm {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Home>) -> Self {
        let mark = Watermark::read();
        let hints = ["Highlighter_{date}_{time}", "输入水印文字", "0–100"];
        let values = [
            prefs::output::template(),
            mark.content,
            mark.opacity.to_string(),
        ];
        let fields = std::array::from_fn(|i| {
            let field = input::field(cx, w, NAMES[i], hints[i], 0, values[i].clone());
            field.update(cx, |f, _| f.compact = true);
            cx.on_blur(&field.focus_handle(cx), w, move |home, w, cx| {
                home.save_capture_field(i, w, cx)
            })
            .detach();
            field
        });
        Self {
            tab: 0,
            languages: None,
            reading_languages: false,
            fields,
            date: mark.date,
            shutter: prefs::enabled(prefs::SHUTTER),
            cursor: prefs::enabled(prefs::CAPTURE_CURSOR),
            auto_save: prefs::enabled(prefs::AUTO_SAVE_COPY),
            serial: prefs::enabled(prefs::KEEP_SERIAL),
            after_ocr: prefs::AfterOcr::load(),
            pin_step: prefs::pin_zoom_step(),
        }
    }

    pub(super) fn input_for(&self, label: &str) -> Option<&Entity<input::TextInput>> {
        NAMES
            .iter()
            .position(|name| *name == label)
            .map(|i| &self.fields[i])
    }
}

impl Home {
    pub(super) fn refresh_ocr_languages(&mut self, cx: &mut Context<Self>) {
        if !self.general.ocr_enabled() || self.capture_form.reading_languages {
            return;
        }
        self.capture_form.reading_languages = true;
        cx.spawn(async move |home, cx| {
            let list = cx.background_spawn(async { installed_languages() }).await;
            let _ = home.update(cx, |home, cx| {
                home.capture_form.reading_languages = false;
                home.capture_form.languages =
                    Some(list.unwrap_or_else(|| "无法读取 Windows OCR 语言包".into()));
                if home.page == 3 && home.tab == 1 {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn save_capture_field(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let field = &self.capture_form.fields[i];
        if field.read(cx).composing() {
            return;
        }
        let text = field.read(cx).query().trim().to_owned();
        let result = match i {
            0 => prefs::output::set_template(&text),
            1 => {
                let mut mark = Watermark::read();
                mark.content = text;
                mark.save()
            }
            _ => {
                let Ok(n) = text.parse::<i64>() else {
                    self.message = Some("水印不透明度请输入 0 到 100 之间的整数");
                    cx.notify();
                    return;
                };
                let mut mark = Watermark::read();
                mark.opacity = n.clamp(0, 100) as u8;
                let value = mark.opacity.to_string();
                field.update(cx, |f, cx| {
                    if f.query() != value {
                        let end = f.query().encode_utf16().count();
                        f.replace_text_in_range(Some(0..end), &value, w, cx);
                    }
                });
                mark.save()
            }
        };
        self.message = result.err();
        cx.notify();
    }

    fn capture_field(
        &self,
        name: &'static str,
        detail: &'static str,
        field: &Entity<input::TextInput>,
        narrow: bool,
        cx: &Context<Self>,
    ) -> Div {
        let input = field.clone();
        let box_ = div()
            .min_w_0()
            .px_2()
            .rounded_md()
            .border_1()
            .border_color(rgb(0xd7e1ec))
            .bg(rgb(0xffffff))
            .when(narrow, |v| v.w(px(108.)))
            .when(!narrow, |v| v.w(gpui::relative(0.45)))
            .capture_key_down(cx.listener(move |home, event: &KeyDownEvent, w, cx| {
                if event.keystroke.key == "enter" && !input.read(cx).composing() {
                    w.focus(&home.focus, cx);
                    cx.stop_propagation();
                }
            }))
            .child(field.clone());
        self.spot(name, entry(false))
            .child(general::label(name, detail))
            .child(box_)
    }

    pub(super) fn capture_page(&self, container: Div, cx: &mut Context<Self>) -> Div {
        let container = container.child(self.page_tabs(&SECTIONS, cx));
        match self.tab {
            1 => return container.child(self.ocr_settings(cx)),
            2 => return container.child(self.pin_settings(cx)),
            _ => {}
        }
        let toggle = |name: &'static str, detail: &'static str, on: bool, last: bool| {
            self.spot(name, entry(last))
                .child(general::label(name, detail))
                .child(
                    switch(name, name, on).on_click(cx.listener(move |home, _, w, cx| {
                        let next = !on;
                        let saved = match name {
                            "复制后自动保存" => prefs::set(prefs::AUTO_SAVE_COPY, next)
                                .then(|| home.capture_form.auto_save = next),
                            "一键快速保存" => return home.send(FAST_SAVE, w, cx),
                            "截图快门音" => prefs::set(prefs::SHUTTER, next)
                                .then(|| home.capture_form.shutter = next),
                            "截图带光标" => prefs::set(prefs::CAPTURE_CURSOR, next)
                                .then(|| home.capture_form.cursor = next),
                            "截图时隐藏主界面" => return home.send(INCLUDE_HOME, w, cx),
                            "截图工具栏显示取色" => return home.send(SHOW_PICKER, w, cx),
                            "序号跨截图保留" => prefs::set(prefs::KEEP_SERIAL, next)
                                .then(|| home.capture_form.serial = next),
                            "记录截图历史" => {
                                gallery::set_enabled(next).then(|| home.keep_shots = next)
                            }
                            "水印附加日期" => {
                                let mut mark = Watermark::read();
                                mark.date = next;
                                mark.save().ok().map(|_| home.capture_form.date = next)
                            }
                            "双击复制截图" => prefs::set(prefs::DOUBLE_COPY, next)
                                .then(|| home.double_copy = next),
                            _ => None,
                        };
                        home.message = saved.is_none().then_some("无法保存截图设置");
                        cx.notify();
                    })),
                )
        };
        let field = |i: usize, detail| {
            self.capture_field(NAMES[i], detail, &self.capture_form.fields[i], i == 2, cx)
        };
        let form = group()
            .child(toggle(
                "复制后自动保存",
                "复制截图后另存一份 PNG。需先选定保存目录。勾选「本次不存历史」会跳过自动保存。",
                self.capture_form.auto_save,
                false,
            ))
            .child(toggle(
                "一键快速保存",
                "保存时直接写入上次使用的目录，首次保存时选择位置。",
                self.states & (1 << 15) != 0,
                false,
            ))
            .child(toggle(
                "截图快门音",
                "打开截图窗口时播放一次快门音，关闭后静音。",
                self.capture_form.shutter,
                false,
            ))
            .child(toggle(
                "截图带光标",
                "在框选和全屏截图的成品中显示截图时的鼠标指针。光标位置在选区外时不显示。",
                self.capture_form.cursor,
                false,
            ))
            .child(toggle(
                "截图时隐藏主界面",
                "开始截图时自动隐藏主窗口，截图结束或取消后恢复。",
                self.states & (1 << 13) == 0,
                false,
            ))
            .child(self.spot("长截图默认方向", self.direction(cx)))
            .child(self.spot("截图导出目录", self.output_row(Folder::Export, cx)))
            .child(field(
                0,
                "在时间戳后附加名称，支持 {app}、{date}、{time}、{datetime}。",
            ))
            .child(toggle(
                "序号跨截图保留",
                "开启后本次运行的多张截图连续编号，关闭后每张从 1 开始。",
                self.capture_form.serial,
                false,
            ))
            .child(toggle(
                "记录截图历史",
                "将截图成品保存在本机，关闭后保留已有记录。",
                self.keep_shots,
                false,
            ))
            .child(self.capture_field(
                "历史数量上限",
                "10–1000 张，达到上限后从最早的历史开始清理。",
                &self.shot_limit,
                true,
                cx,
            ))
            .child(self.spot("截图历史存储目录", self.output_row(Folder::History, cx)))
            .child(self.capture_field(
                "截图选区遮罩",
                "支持十六进制颜色或 rgba。",
                &self.mask,
                false,
                cx,
            ))
            .child(field(1, "选择水印工具时使用的默认文字。"))
            .child(field(2, "0–100%"))
            .child(toggle(
                "水印附加日期",
                "在水印文字后附加年月日和时分秒。",
                self.capture_form.date,
                false,
            ))
            .child(toggle("双击复制截图", "", self.double_copy, false))
            .child(toggle(
                "截图工具栏显示取色",
                "在选区工具栏中显示取色工具。",
                self.states & (1 << 14) != 0,
                true,
            ));
        container.child(form)
    }

    fn ocr_settings(&self, cx: &Context<Self>) -> Div {
        const LABELS: [&str; 3] = ["显示识别结果", "复制全部文本", "复制文本并关闭截图"];
        let current = self.capture_form.after_ocr as usize;
        let select = control("ocr-after-action", LABELS[current], false)
            .aria_label(format!("识别后操作，{}", LABELS[current]))
            .w(px(176.))
            .justify_between()
            .child(icon("\u{e70d}").text_size(px(11.)))
            .on_click(cx.listener(move |home, _, w, cx| {
                let Some(index) = toolbar::choose(&LABELS, current, w) else {
                    return;
                };
                let mode = prefs::AfterOcr::ALL[index];
                if mode.save() {
                    home.capture_form.after_ocr = mode;
                    home.message = None;
                } else {
                    home.message = Some("无法保存识别后操作");
                }
                cx.notify();
            }));
        group()
            .child(
                self.spot("识别模型", entry(false))
                    .child(general::label(
                        "识别模型",
                        "根据 Windows 首选语言在本机识别。",
                    ))
                    .child(note("Windows OCR")),
            )
            .when(self.general.ocr_enabled(), |rows| {
                let languages = self
                    .capture_form
                    .languages
                    .as_deref()
                    .unwrap_or("正在读取本机识别语言…");
                rows.child(
                    self.spot("运行状态", entry(false))
                        .child(general::label("运行状态", "").child(note(languages.to_owned()))),
                )
            })
            .when(!self.general.ocr_enabled(), |rows| {
                rows.child(
                    self.spot("运行状态", entry(false))
                        .child(general::label(
                            "文本识别已关闭",
                            "在「通用」中启用后可使用截图识字。",
                        ))
                        .child(control("ocr-enable-link", "前往通用", false).on_click(
                            cx.listener(|home, _, w, cx| home.open_hit(7, 0, "文本识别", w, cx)),
                        )),
                )
            })
            .child(
                self.spot("识别后操作", entry(true))
                    .child(general::label(
                        "识别后操作",
                        "仅用于新截图的文本识别。复制失败时保留识别结果。",
                    ))
                    .child(select),
            )
    }

    fn pin_settings(&self, cx: &Context<Self>) -> Div {
        let step = self.capture_form.pin_step;
        const LABELS: [&str; prefs::PIN_ZOOM_STEPS.len()] =
            ["5%", "10%", "15%", "20%", "25%", "50%"];
        let current = prefs::PIN_ZOOM_STEPS
            .iter()
            .position(|&s| s == step)
            .unwrap_or(1);
        let select = control("pin-zoom-step", LABELS[current], false)
            .aria_label(format!("贴图滚轮缩放步进，{step}%"))
            .w(px(128.))
            .justify_between()
            .child(icon("\u{e70d}").text_size(px(11.)))
            .on_click(cx.listener(move |home, _, w, cx| {
                let steps = prefs::PIN_ZOOM_STEPS;
                let Some(index) = toolbar::choose(&LABELS, current, w) else {
                    return;
                };
                if prefs::set_pin_zoom_step(steps[index]) {
                    home.capture_form.pin_step = steps[index];
                    home.message = None;
                } else {
                    home.message = Some("无法保存贴图滚轮缩放步进");
                }
                cx.notify();
            }));
        group()
            .child(
                self.spot("贴图滚轮缩放步进", entry(false))
                    .child(general::label(
                        "贴图滚轮缩放步进",
                        "每格的缩放比例，默认 10%。更改对新建贴图生效。",
                    ))
                    .child(select),
            )
            .child(self.spot("滚轮调透明度", entry(true)).child(general::label(
                "滚轮调透明度",
                "贴图窗口内按住 Ctrl 滚动滚轮，点击穿透时不可用。",
            )))
    }
}

impl Home {
    pub(super) fn ask_delay(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.cancel_recording(w);
        self.message = None;
        self.delay_toast = None;
        self.delay_error = false;
        let field = input::field(cx, w, "延迟秒数", "", 1, "3".into());
        field.update(cx, |field, cx| field.focus_and_select_all(w, cx));
        self.delay = Some(field);
        cx.notify();
    }

    pub(super) fn finish_delay(&mut self, accept: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.delay.take() else {
            return;
        };
        if !accept {
            w.focus(&self.focus, cx);
            cx.notify();
            return;
        }
        let value = field.read(cx).query().trim();
        let seconds = if value.is_empty() {
            0
        } else if let Ok(n) = value.parse::<u16>() {
            n
        } else {
            self.delay_error = true;
            field.update(cx, |field, cx| field.focus_and_select_all(w, cx));
            self.delay = Some(field);
            cx.notify();
            return;
        };
        w.focus(&self.focus, cx);
        let cmd = if seconds == 0 {
            CAPTURE
        } else {
            REGION_DELAY | (usize::from(seconds) << 8)
        };
        self.send(cmd, w, cx);
        if seconds > 0 && self.message.is_none() {
            let timer = cx
                .background_executor()
                .timer(std::time::Duration::from_millis(1500));
            let task = cx.spawn_in(w, async move |view, cx| {
                timer.await;
                let _ = view.update_in(cx, |this, _, cx| {
                    this.delay_toast = None;
                    cx.notify();
                });
            });
            self.delay_toast = Some((seconds, task));
        }
    }

    pub(super) fn delay_dialog(
        &self,
        field: &Entity<input::TextInput>,
        w: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let dialog = div()
            .id("capture-delay")
            .occlude()
            .w(w.viewport_size().width)
            .h(w.viewport_size().height)
            .bg(gpui::rgba(0x13263666))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(352.))
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .rounded_lg()
                    .bg(rgb(0xffffff))
                    .shadow_lg()
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("延迟秒数"),
                    )
                    .child(
                        div()
                            .px_2()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(if self.delay_error { 0xbc4343 } else { 0x3683cc }))
                            .child(field.clone()),
                    )
                    .when(self.delay_error, |v| {
                        v.child(note("请输入 0 到 65535 之间的整数").text_color(rgb(0xbc4343)))
                    })
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(control("delay-ok", "确定", true).on_click(
                                cx.listener(|this, _, w, cx| this.finish_delay(true, w, cx)),
                            ))
                            .child(control("delay-cancel", "取消", false).on_click(
                                cx.listener(|this, _, w, cx| this.finish_delay(false, w, cx)),
                            )),
                    ),
            );
        gpui::deferred(
            gpui::anchored()
                .position(gpui::point(px(0.), px(0.)))
                .child(dialog),
        )
        .priority(2)
    }

    pub(super) fn direction(&self, cx: &Context<Self>) -> Div {
        let horizontal = self.states & (1 << 22) != 0;
        let label = if horizontal { "横向" } else { "纵向" };
        entry(false)
            .child(div().flex_1().text_size(px(14.)).child("长截图默认方向"))
            .child(
                control("long-direction", label, false)
                    .aria_label(format!("长截图默认方向，{label}"))
                    .w(px(128.))
                    .justify_between()
                    .child(icon("\u{e70d}").text_size(px(11.)))
                    .on_click(cx.listener(|this, _, w, cx| {
                        let Some(hwnd) = handle(w) else {
                            return;
                        };
                        let current = usize::from(this.states & (1 << 22) != 0) + 1;
                        // A native popup keeps keyboard navigation, monitor
                        // clipping and dismissal outside the field consistent.
                        let choice = unsafe {
                            let mut p = POINT::default();
                            if GetCursorPos(&mut p) == 0 {
                                return;
                            }
                            let menu = CreatePopupMenu();
                            if menu.is_null() {
                                return;
                            }
                            for (id, text) in [(1, "纵向"), (2, "横向")] {
                                let flags = MF_STRING | if current == id { MF_CHECKED } else { 0 };
                                AppendMenuW(menu, flags, id, platform_win::wide(text).as_ptr());
                            }
                            let id = TrackPopupMenu(
                                menu,
                                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTALIGN,
                                p.x,
                                p.y,
                                0,
                                hwnd,
                                std::ptr::null(),
                            );
                            DestroyMenu(menu);
                            id as usize
                        };
                        if matches!(choice, 1 | 2) && current != choice {
                            this.send(LONG_DIRECTION, w, cx);
                        }
                    })),
            )
    }
}
