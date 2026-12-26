use super::*;
use platform_win::locale::pick;
use prefs::pinned_tools::{Extra, Slots};

impl Home {
    fn save_pins(&mut self, expected: Slots, next: Slots, cx: &mut Context<Self>) {
        // The native More menu may have updated the slots while the picker
        // was open. Never silently replace a different pair.
        let current = Slots::load();
        if current != expected {
            self.capture_form.pins = current;
            self.message = Some(pick(
                "固定工具已更改，请重新选择",
                "Pinned tools changed. Choose again.",
                "固定工具已變更，請重新選擇",
            ));
        } else if next.save() {
            self.capture_form.pins = next;
            self.message = None;
        } else {
            self.message = Some("无法保存截图设置");
        }
        cx.notify();
    }

    pub(super) fn pinned_tools(&self, cx: &mut Context<Self>) -> Div {
        let slots = self.capture_form.pins;
        let empty = pick("不固定", "None", "不固定");
        let mut content = div().flex().flex_col().w_full();
        for index in 0..2 {
            let label = [
                pick("固定工具 1", "Pinned tool 1", "固定工具 1"),
                pick("固定工具 2", "Pinned tool 2", "固定工具 2"),
            ][index];
            let current = slots.get(index);
            let visible = |tool: Extra| {
                Some(tool) != slots.get(1 - index)
                    && (tool != Extra::Picker || self.states & (1 << 14) != 0)
            };
            let select = self.picker.button(
                format!("capture-pin-{index}"),
                label.into(),
                current.map_or(empty, |tool| tr(tool.label())).to_owned(),
                240.,
                true,
                current.map(|v| (v as u8).to_string()),
                || {
                    std::iter::once((None, empty.to_owned()))
                        .chain(
                            Extra::CHOICES
                                .into_iter()
                                .filter(|(tool, _)| visible(*tool))
                                .map(|(tool, title)| {
                                    (Some((tool as u8).to_string()), tr(title).to_owned())
                                }),
                        )
                        .collect()
                },
                move |home, id, _, cx| {
                    let tool = match id {
                        Some(id) => {
                            let Some(tool) = id.parse::<u8>().ok().and_then(Extra::from_id) else {
                                return;
                            };
                            Some(tool)
                        }
                        None => None,
                    };
                    if let Some(next) = slots.replace(index, tool) {
                        home.save_pins(slots, next, cx);
                    }
                },
                cx,
            );
            content = content.child(
                entry(false)
                    .child(div().flex_1().min_w_0().child(label))
                    .child(select),
            );
        }
        content.child(
            entry(false)
                .child(div().flex_1().min_w_0().child(note(pick(
                    "也可从截图「更多」调整。空间不足或当前模式不可用时，固定项会让位。",
                    "You can also pin tools from More. The strip adapts to screen space and editing mode.",
                    "也可從截圖「更多」調整。空間不足或目前模式無法使用時，固定項會讓位。",
                ))))
                .child(action_button("capture-pins-default", pick(
                    "恢复默认", "Reset pins", "還原預設",
                ).into(), false, slots != Slots::default())
                .on_click(cx.listener(move |home, _, _, cx| {
                    if slots != Slots::default() {
                        home.save_pins(slots, Slots::default(), cx);
                    }
                }))),
        )
    }
}
