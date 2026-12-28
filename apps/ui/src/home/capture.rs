use platform_win::locale::tr;
use super::toolbar::{entry, group};
use super::*;
use highlighter_host::settings::{self as prefs, PrivacyRules, watermark::Watermark};
mod pins;

pub(super) const SECTION_COUNT: usize = 3;

pub(super) struct CaptureForm {
    pub(super) ocr: ocr::Settings,
    pub(super) fields: [Entity<input::TextInput>; 3],
    date: bool,
    shutter: bool,
    cursor: bool,
    auto_save: bool,
    simple_toolbar: bool,
    pub(super) pins: prefs::pinned_tools::Slots,
    serial: bool,
    privacy: PrivacyRules,
    pin_step: u32,
}
const NAMES: [&str; 3] = ["文件命名模板", "水印文字", "水印不透明度"];

type PrivacyField = fn(&mut PrivacyRules) -> &mut bool;
const PRIVACY_FIELDS: [(&str, PrivacyField); 6] = [
    ("中国大陆手机号", |r| &mut r.phone),
    ("中国大陆身份证号", |r| &mut r.id_card),
    ("API 密钥与令牌", |r| &mut r.api_key),
    ("电子邮箱", |r| &mut r.email),
    ("银行卡号", |r| &mut r.bank_card),
    ("IPv4 地址", |r| &mut r.ipv4),
];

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
            ocr: ocr::Settings::new(w, cx),
            fields,
            date: mark.date,
            shutter: prefs::enabled(prefs::SHUTTER),
            cursor: prefs::enabled(prefs::CAPTURE_CURSOR),
            auto_save: prefs::enabled(prefs::AUTO_SAVE_COPY),
            simple_toolbar: prefs::enabled(prefs::SIMPLE_TOOLBAR),
            pins: prefs::pinned_tools::Slots::load(),
            serial: prefs::enabled(prefs::KEEP_SERIAL),
            privacy: PrivacyRules::load(),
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
                input::sync_text(field, &mark.opacity.to_string(), w, cx);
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
            .rounded(general::edge(6.))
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
        match self.tab {
            1 => return container.child(self.module_row(0, cx)).child(self.ocr_settings(cx)),
            2 => return container.child(self.pin_settings(cx))
                .child(note("右键贴图开启穿透。在托盘菜单中指向编号可定位，单击恢复该贴图。按 Ctrl+Shift+F10 恢复全部。")),
            _ => {}
        }
        let direction = self.direction(cx);
        let pinned = self.capture_form.simple_toolbar.then(|| self.pinned_tools(cx));
        let toggle = |name: &'static str, detail: &'static str, on: bool, last: bool| {
            self.spot(name, entry(last))
                .child(general::label(name, detail))
                .child(
                    switch(name, name, on).on_click(cx.listener(move |home, _, w, cx| {
                        let next = !on;
                        let saved = match name {
                            "复制后自动保存" => prefs::set(prefs::AUTO_SAVE_COPY, next)
                                .then(|| home.capture_form.auto_save = next),
                            "保存时使用导出目录" => return home.send(FAST_SAVE, w, cx),
                            "截图快门音" => prefs::set(prefs::SHUTTER, next)
                                .then(|| home.capture_form.shutter = next),
                            "截图带光标" => prefs::set(prefs::CAPTURE_CURSOR, next)
                                .then(|| home.capture_form.cursor = next),
                            "截图时隐藏主界面" => {
                                let cmd = if next { HIDE_HOME_ON } else { HIDE_HOME_OFF };
                                return home.send(cmd, w, cx);
                            }
                            "精简截图工具栏" => prefs::set(prefs::SIMPLE_TOOLBAR, next)
                                .then(|| home.capture_form.simple_toolbar = next),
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
        container
            .child(title("选区与工具栏"))
            .child(group()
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
                .child(self.spot("长截图默认方向", direction))
                .child(self.capture_field(
                    "截图选区遮罩",
                    "支持十六进制颜色或 rgba。",
                    &self.mask,
                    false,
                    cx,
                ))
                .child(toggle("双击复制截图", "", self.double_copy, false))
                .child(toggle(
                    "精简截图工具栏",
                    "普通截图默认直达常用标注、识字和输出。选中工具后显示属性，关闭可恢复完整栏。下次截图生效。",
                    self.capture_form.simple_toolbar,
                    false,
                ))
                .children(pinned)
                .child(toggle(
                    "截图工具栏显示取色",
                    "在选区工具栏中显示取色工具。",
                    self.states & (1 << 14) != 0,
                    true,
                ))
            )
            .child(title("文件与输出"))
            .child(group()
                .child(self.spot("截图导出目录", self.output_row(Folder::Export, cx)))
                .child(field(
                    0,
                    "在时间戳后附加名称，支持 {app}、{date}、{time}、{datetime}。",
                ))
                .child(toggle(
                    "复制后自动保存",
                    "复制截图后另存一份 PNG。需先选定保存目录。勾选「本次不存历史」会跳过自动保存。",
                    self.capture_form.auto_save,
                    false,
                ))
                .child(toggle(
                    "保存时使用导出目录",
                    "保存时直接写入上次使用的目录，首次保存时选择位置。",
                    self.states & (1 << 15) != 0,
                    true,
                ))
            )
            .child(title("标注与水印"))
            .child(group()
                .child(toggle(
                    "序号跨截图保留",
                    "开启后本次运行的多张截图连续编号，关闭后每张从 1 开始。",
                    self.capture_form.serial,
                    false,
                ))
                .child(field(1, "选择水印工具时使用的默认文字。"))
                .child(field(2, "0–100%"))
                .child(toggle(
                    "水印附加日期",
                    "在水印文字后附加年月日和时分秒。",
                    self.capture_form.date,
                    true,
                ))
            )
            .child(self.spot("一键隐私涂抹", title("一键隐私涂抹")))
            .child(self.privacy_settings(cx))
            .child(title("历史"))
            .child(group()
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
            )
    }

    fn privacy_settings(&self, cx: &Context<Self>) -> Div {
        let mut rules = self.capture_form.privacy;
        let mut card = group().child(note(
            "点击截图工具栏的「一键隐私涂抹」时，用本地 OCR 识别并遮挡所选信息。分享前请检查有无遗漏或误遮。",
        ));
        if !self.general.ocr_enabled() {
            card = card.child(note("文字识别已关闭，请在「设置 → 文字识别」启用"));
        } else if !rules.any() {
            card = card.child(note("请至少开启一类信息，才能使用一键隐私涂抹。"));
        }
        // Two columns on wide pages. Wrap each pair at smaller widths or high zoom.
        for (i, pair) in PRIVACY_FIELDS.chunks(2).enumerate() {
            let mut row = entry(i + 1 == PRIVACY_FIELDS.len().div_ceil(2))
                .flex_wrap()
                .gap_x(px(24.))
                .gap_y(px(8.));
            for &(name, field) in pair {
                let toggle = switch(name, name, *field(&mut rules)).on_click(
                    cx.listener(move |home, _, _, cx| {
                        let mut next = home.capture_form.privacy;
                        let value = field(&mut next);
                        *value = !*value;
                        if next.save() {
                            home.capture_form.privacy = next;
                            home.message = None;
                        } else {
                            home.message = Some("无法保存截图设置");
                        }
                        cx.notify();
                    }),
                );
                let cell = div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .flex_grow_1()
                    .flex_basis(px(212.))
                    .child(general::label(name, ""))
                    .child(toggle);
                row = row.child(self.spot(name, cell));
            }
            card = card.child(row);
        }
        card
    }

    fn pin_settings(&self, cx: &mut Context<Self>) -> Div {
        let step = self.capture_form.pin_step;
        const LABELS: [&str; prefs::PIN_ZOOM_STEPS.len()] =
            ["5%", "10%", "15%", "20%", "25%", "50%"];
        let current = prefs::PIN_ZOOM_STEPS
            .iter()
            .position(|&s| s == step)
            .unwrap_or(1);
        let select = self.picker.setting(
            "pin-zoom-step", "贴图滚轮缩放步进", LABELS, current, 128., true, cx,
            |home, index, _, cx| {
                let step = prefs::PIN_ZOOM_STEPS[index];
                if prefs::set_pin_zoom_step(step) {
                    home.capture_form.pin_step = step;
                    home.message = None;
                } else {
                    home.message = Some("无法保存贴图滚轮缩放步进");
                }
                cx.notify();
            },
        );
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

#[test]
fn privacy_controls_are_independent_and_localized() {
    let mut rules = PrivacyRules::default();
    for (name, field) in PRIVACY_FIELDS {
        assert!(platform_win::locale::search_names(name).is_some(), "{name}");
        let enabled = field(&mut rules);
        *enabled = !*enabled;
    }
    assert_eq!(
        rules,
        PrivacyRules {
            phone: false,
            id_card: false,
            api_key: false,
            email: false,
            bank_card: true,
            ipv4: true,
        }
    );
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
                self.delay_trail.track(div())
                    .w(px(352.))
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .rounded(general::radius())
                    .bg(rgb(0xffffff))
                    .shadow_lg()
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(tr("延迟秒数")),
                    )
                    .child(
                        div()
                            .px_2()
                            .rounded(general::edge(6.))
                            .border_1()
                            .border_color(if self.delay_error { gpui::rgb(general::colors().danger) } else { field_focus_color() })
                            .child(field.clone()),
                    )
                    .when(self.delay_error, |v| {
                        v.child(note("请输入 0 到 65535 之间的整数").text_color(gpui::rgb(general::colors().danger)))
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
                .child(enter(dialog, "delay-in", Effect::Overlay)),
        )
        .priority(2)
    }

    fn direction(&self, cx: &mut Context<Self>) -> Div {
        let current = usize::from(self.states & (1 << 22) != 0);
        entry(false)
            .child(div().flex_1().text_size(px(14.)).child(tr("长截图默认方向")))
            .child(self.picker.setting(
                "long-direction", "长截图默认方向", ["纵向", "横向"], current, 128., true, cx,
                |this, next, w, cx| {
                    if next != usize::from(this.states & (1 << 22) != 0) {
                        this.send(LONG_DIRECTION, w, cx);
                    }
                },
            ))
    }
}
