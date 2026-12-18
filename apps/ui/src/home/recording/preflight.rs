//! Only a deliberate click opens the microphone. Drop ends a pending check.
use super::*;

impl Page {
    pub(super) fn check_microphone(&mut self, cx: &mut Context<Self>) {
        if self.status.active() || !self.settings.audio_microphone || self.player.is_some() {
            return;
        }
        self.mic_check = None;
        self.mic_tick = None;
        self.microphones = host_recording::microphones();
        let device = self.settings.audio_microphone_device_id.clone();
        match host_recording::MicCheck::start(device) {
            Ok(check) => {
                self.message = None;
                self.mic_check = Some(check);
                self.mic_tick = Some(cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor()
                            .timer(Duration::from_millis(120))
                            .await;
                        let active = this.update(cx, |this, cx| {
                            cx.notify();
                            this.mic_check.as_ref().is_some_and(|meter| !meter.done())
                        });
                        if !matches!(active, Ok(true)) {
                            break;
                        }
                    }
                }));
            }
            Err(message) => self.message = Some(message.into()),
        }
        cx.notify();
    }

    pub(super) fn sound_check_panel(&self, cx: &mut Context<Self>) -> Option<Div> {
        let meter = self.mic_check.as_ref()?;
        let done = meter.done();
        let level = meter.level();
        let message = match (done, meter.failed(), level) {
            (false, _, _) => "请说几句话，最多检查 5 秒。声音不会保存。",
            (_, true, _) => "无法读取麦克风，请检查设备连接和 Windows 权限。",
            (_, _, 0..=9) => "没有检测到声音，请检查静音开关或更换设备。",
            (_, _, 10..=79) => "音量偏低，请靠近麦克风或提高输入音量。",
            _ => "已检测到麦克风声音",
        };
        let color = if meter.failed() || level < 80 {
            0xb56a00
        } else {
            0x2e7d51
        };
        Some(
            toolbar::group()
                .py(px(12.))
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(note(message).text_color(rgb(color)))
                        .when(done, |row| {
                            row.child(
                                control("mic-retry", "重新检查", false).on_click(
                                    cx.listener(|this, _, _, cx| this.check_microphone(cx)),
                                ),
                            )
                        })
                        .when(done && (meter.failed() || level < 80), |row| {
                            row.child(
                                control("mic-settings", "麦克风权限", false).on_click(
                                    |_, _, cx| cx.open_url("ms-settings:privacy-microphone"),
                                ),
                            )
                            .child(
                                control("mic-off", "关闭麦克风", false).on_click(
                                    cx.listener(|this, _, _, cx| this.toggle_audio_microphone(cx)),
                                ),
                            )
                        })
                        .child(
                            control("mic-close", if done { "关闭" } else { "停止检查" }, false)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.mic_check = None;
                                    this.mic_tick = None;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(7.))
                        .rounded_full()
                        .bg(rgb(0xdce5ef))
                        .child(
                            div()
                                .h_full()
                                .rounded_full()
                                .bg(rgb(color))
                                .w(gpui::relative((level as f32 / 1000.).sqrt())),
                        ),
                ),
        )
    }
}
