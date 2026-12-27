use super::*;
use gpui::{RenderImage, Role};
use highlighter_host::QrCode;
use platform_win::tr_format;

#[derive(Default)]
pub(super) struct Choices {
    scan: Option<QrScan>,
    active: usize,
    selected: Option<usize>,
    map: Option<Arc<RenderImage>>,
    pub(super) outline: Option<(u32, u32)>,
    scroll: gpui::ScrollHandle,
    keyboard_at: Option<gpui::Point<gpui::Pixels>>,
    error: bool,
}

fn destination(key: &str, active: usize, n: usize) -> Option<usize> {
    if n == 0 || active >= n {
        return None;
    }
    match key {
        "left" | "up" => Some((active + n - 1) % n),
        "right" | "down" => Some((active + 1) % n),
        digit => digit
            .parse::<usize>()
            .ok()
            .filter(|i| (1..=n).contains(i))
            .map(|i| i - 1),
    }
}

impl Choices {
    pub(super) fn count(&self) -> usize {
        self.scan.as_ref().map_or(0, |s| s.codes.len())
    }

    // A keyboard reveal can move a different row under a stationary mouse.
    // Do not switch to that row until the user actually moves the pointer.
    fn pointer_moved(&mut self, position: gpui::Point<gpui::Pixels>) -> bool {
        if self.keyboard_at == Some(position) {
            return false;
        }
        self.keyboard_at = None;
        true
    }
}

fn warning(code: &QrCode) -> Option<&'static str> {
    if code.conflict {
        Some(pick(
            "同一位置结果冲突，请重新框选",
            "Conflicting results. Select a smaller area.",
            "同一位置結果衝突，請重新框選",
        ))
    } else if code.sensitive {
        Some(pick(
            "敏感码已遮盖，确认后显示文字",
            "Private code hidden. Confirm to reveal text.",
            "敏感碼已遮蓋，確認後顯示文字",
        ))
    } else {
        None
    }
}

fn still_selected(code: &QrCode, text: &str, link: Option<&str>) -> bool {
    !code.conflict && !text.is_empty() && code.text == text && code.link.as_deref() == link
}

fn confirm_label(code: &QrCode, number: usize) -> String {
    if code.conflict {
        tr_format!(
            "{number} 号冲突，请重框",
            "#{number} conflict. Recrop.",
            "{number} 號衝突，請重框"
        )
    } else if code.sensitive {
        tr_format!(
            "显示 {number} 号敏感内容",
            "Reveal private #{number}",
            "顯示 {number} 號敏感內容"
        )
    } else {
        tr_format!(
            "查看 {number} 号  (Enter)",
            "View #{number}  (Enter)",
            "查看 {number} 號  (Enter)"
        )
    }
}

fn label(code: &QrCode, w: u32, h: u32) -> String {
    let [x, y, r, b] = code.bounds;
    let part = |a: u32, b: u32, size: u32| ((a + b) * 3 / (2 * size)).min(2);
    let i = (part(y, b, h) * 3 + part(x, r, w)) as usize;
    let place = pick(
        [
            "左上", "上方", "右上", "左侧", "中间", "右侧", "左下", "下方", "右下",
        ],
        [
            "Top left",
            "Top",
            "Top right",
            "Left",
            "Center",
            "Right",
            "Bottom left",
            "Bottom",
            "Bottom right",
        ],
        [
            "左上", "上方", "右上", "左側", "中間", "右側", "左下", "下方", "右下",
        ],
    )[i];
    let kind = if code.conflict {
        pick("结果冲突，请重框", "Conflict, recrop", "結果衝突，請重框")
    } else if code.sensitive {
        pick("已隐藏，确认显示", "Hidden, show", "已隱藏，確認顯示")
    } else if code.link.is_some() {
        pick("网页", "Web", "網頁")
    } else {
        tr("文本")
    };
    format!("{place} · {kind}")
}

impl ResultView {
    pub(super) fn choosing(&self) -> bool {
        self.choices.count() > 0 && self.choices.selected.is_none()
    }

    pub(super) fn choice_warning(&self) -> Option<&'static str> {
        if !self.choosing() {
            return None;
        }
        warning(self.choices.scan.as_ref()?.codes.get(self.choices.active)?)
    }

    pub(super) fn position_focus(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.choices.keyboard_at = Some(w.mouse_position());
        w.focus(&self.focus, cx);
    }

    pub(super) fn install(&mut self, scan: QrScan, cx: &mut Context<Self>) {
        let keep = self
            .choices
            .selected
            .and_then(|index| scan.codes.get(index))
            .is_some_and(|code| still_selected(code, &self.text, self.link.as_deref()));
        // Enhanced scanning can discover a private code elsewhere, or flag
        // an existing position as conflicting. A cached overview is stale
        // even when the current position number hasn't changed.
        if let Some(old) = self.choices.map.take() {
            cx.drop_image(old, None);
        }
        self.choices.scan = Some(scan);
        self.choices.error = false;
        if keep {
            // Finding another code must not destroy a user's text selection.
            cx.notify();
            return;
        }
        let auto = self
            .choices
            .scan
            .as_ref()
            .and_then(|s| match s.codes.as_slice() {
                [only] if !only.sensitive && !only.conflict => Some(0),
                _ => None,
            });
        self.clear_choice(cx);
        if let Some(index) = auto {
            self.confirm(index, cx);
        }
    }

    pub(super) fn refresh_outline(&mut self, cx: &mut Context<Self>) {
        if self.choosing() {
            self.locate(self.choices.active, cx);
        }
    }

    fn locate(&mut self, index: usize, cx: &mut Context<Self>) {
        let tones = home::general::colors();
        let outline = (tones.primary, tones.on_primary);
        if self.choices.active == index
            && self.choices.map.is_some()
            && self.choices.outline == Some(outline)
        {
            return;
        }
        let Some((w, h, pixels)) = self
            .choices
            .scan
            .as_ref()
            .and_then(|s| s.location_with_outline(index, outline.0, outline.1))
        else {
            return;
        };
        let Some(data) = image::RgbaImage::from_raw(w, h, pixels) else {
            return;
        };
        if let Some(previous) = self.choices.map.take() {
            cx.drop_image(previous, None);
        }
        self.choices.map = Some(Arc::new(RenderImage::new([image::Frame::new(data)])));
        self.choices.outline = Some(outline);
        self.choices.active = index;
        cx.notify();
    }

    fn reset_text(&mut self) {
        self.text = SharedString::default();
        self.link = None;
        self.anchor = 0;
        self.caret = 0;
        self.drag = false;
        self.copied = None;
        self.reset = None;
    }

    pub(super) fn clear_choice(&mut self, cx: &mut Context<Self>) {
        self.reset_text();
        self.choices.selected = None;
        self.choices.scroll.scroll_to_item(self.choices.active);
        self.locate(self.choices.active, cx);
        cx.notify();
    }

    fn confirm(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(code) = self.choices.scan.as_ref().and_then(|s| s.codes.get(index)) else {
            return;
        };
        if code.conflict {
            return;
        }
        let (text, link) = (code.text.clone(), code.link.clone());
        self.reset_text();
        self.text = text.into();
        self.link = link;
        self.choices.selected = Some(index);
        self.choices.active = index;
        if let Some(previous) = self.choices.map.take() {
            cx.drop_image(previous, None);
        }
        cx.notify();
    }

    pub(super) fn choice_key(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let stroke = &event.keystroke;
        if !self.choosing()
            || stroke.modifiers.control
            || stroke.modifiers.alt
            || stroke.modifiers.platform
        {
            return false;
        }
        let n = self.choices.count();
        let active = self.choices.active;
        if stroke.key == "enter" {
            // A tabbed button handles its own key release. In particular,
            // Enter on Close must never disclose a selected code.
            if !self.focus.is_focused(w) {
                return false;
            }
            if !event.is_held {
                self.confirm(active, cx);
            }
        } else if let Some(index) = destination(stroke.key.as_str(), active, n) {
            self.choices.scroll.scroll_to_item(index);
            self.locate(index, cx);
            cx.notify(); // The same number may have been scrolled off screen.
        } else {
            return false;
        }
        self.position_focus(w, cx);
        w.prevent_default();
        true
    }

    fn more(&mut self, cx: &mut Context<Self>) {
        let Some(scan) = self
            .choices
            .scan
            .as_ref()
            .filter(|s| s.can_continue() && !self.loading)
            .cloned()
        else {
            return;
        };
        self.loading = true;
        self.choices.error = false;
        let stop = self.stop.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    std::panic::catch_unwind(move || scan.more(&stop))
                        .ok()
                        .flatten()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                if let Some(scan) = result {
                    this.install(scan, cx);
                } else {
                    this.choices.error = true;
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn picker(&self, theme: crate::palette::Palette, cx: &Context<Self>) -> Div {
        let scan = self.choices.scan.as_ref().unwrap();
        let active = self.choices.active;
        let mut rows = div()
            .id("qr-positions")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.choices.scroll);
        for (i, code) in scan.codes.iter().enumerate() {
            let title = format!("{}   {}", i + 1, label(code, scan.width, scan.height));
            rows = rows.child(
                div()
                    .id(("qr-position", i))
                    .debug_selector(move || format!("qr-position-{i}"))
                    .role(Role::Button)
                    .aria_label(title.clone())
                    .aria_selected(i == active)
                    .aria_position_in_set(i + 1)
                    .aria_size_of_set(scan.codes.len())
                    .rounded(theme.radius.min(px(6.)))
                    .border_1()
                    .mb(px(4.))
                    .px(px(10.))
                    .py(px(if theme.compact { 5. } else { 8. }))
                    .text_size(px(13.))
                    .border_color(if i == active {
                        theme.accent
                    } else {
                        theme.divider
                    })
                    .bg(if i == active {
                        theme.soft
                    } else {
                        theme.surface
                    })
                    .text_color(if i == active {
                        theme.on_soft
                    } else if code.conflict {
                        theme.danger
                    } else {
                        theme.text
                    })
                    .child(title)
                    .on_mouse_move(cx.listener(move |this, e: &gpui::MouseMoveEvent, _, cx| {
                        if this.choosing() && this.choices.pointer_moved(e.position) {
                            this.locate(i, cx);
                        }
                    }))
                    .when(!code.conflict, |d| {
                        d.cursor_pointer()
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.confirm(i, cx);
                                this.position_focus(w, cx);
                            }))
                    }),
            );
        }
        let number = active + 1;
        let can = !scan.codes[active].conflict;
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .rounded(theme.radius.min(px(10.)))
                            .border_1()
                            .border_color(theme.divider)
                            .bg(theme.panel)
                            .overflow_hidden()
                            .when_some(self.choices.map.clone(), |d, map| {
                                d.child(
                                    gpui::img(map)
                                        .size_full()
                                        .object_fit(gpui::ObjectFit::Contain),
                                )
                            }),
                    )
                    .child(
                        home::action_button(
                            "qr-confirm",
                            confirm_label(&scan.codes[active], number).into(),
                            true,
                            can,
                        )
                        .when(can, |d| {
                            d.on_click(cx.listener(move |this, _, w, cx| {
                                if this.choosing() && this.choices.active == active {
                                    this.confirm(active, cx);
                                }
                                this.position_focus(w, cx);
                            }))
                        }),
                    ),
            )
            .child(rows)
    }

    pub(super) fn scan_footer(&self, theme: crate::palette::Palette, cx: &Context<Self>) -> Div {
        let scan = self.choices.scan.as_ref().unwrap();
        let n = scan.codes.len();
        let label = if self.choices.error {
            pick(
                "继续扫描失败，已保留结果",
                "Scan failed, previous results kept",
                "繼續掃描失敗，已保留結果",
            )
            .to_owned()
        } else if scan.overflow {
            pick(
                "超过 9 处，请缩小选区",
                "Over 9 positions. Select a smaller area.",
                "超過 9 處，請縮小選區",
            )
            .to_owned()
        } else if self.loading {
            tr("正在扫描二维码…").to_owned()
        } else if let Some(i) = self.choices.selected {
            let number = i + 1;
            tr_format!(
                "已找到 {n} 处 · 当前 {number} 号",
                "{n} found · viewing #{number}",
                "已找到 {n} 處 · 目前 {number} 號"
            )
        } else {
            tr_format!(
                "已找到 {n} 处 · 数字键选位置，Enter 确认",
                "{n} found · select by number, then Enter",
                "已找到 {n} 處 · 數字鍵選位置，Enter 確認"
            )
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                note(label)
                    .flex_1()
                    .min_w_0()
                    .when(self.choices.error || scan.overflow, |line| {
                        line.text_color(theme.danger)
                    }),
            )
            .when(!self.loading && scan.can_continue(), |d| {
                d.child(
                    control("qr-more", pick("继续查找", "Scan more", "繼續尋找"), false).on_click(
                        cx.listener(|this, _, w, cx| {
                            this.position_focus(w, cx);
                            this.more(cx);
                        }),
                    ),
                )
            })
    }
}

#[test]
fn code_labels_never_disclose_payloads() {
    let mut code = QrCode {
        text: "hidden.example".into(),
        link: None,
        bounds: [10, 10, 100, 100],
        sensitive: true,
        conflict: false,
    };
    let left = label(&code, 640, 320);
    code.bounds = [480, 10, 630, 100];
    let right = label(&code, 640, 320);
    assert_ne!(left, right);
    assert!(!left.contains(&code.text) && !right.contains(&code.text));
    assert!(still_selected(&code, &code.text, None));
    assert!(!still_selected(&code, "different", None));
    assert!(!still_selected(
        &code,
        &code.text,
        Some("https://example.com/")
    ));
    let private = warning(&code).unwrap();
    let reveal = confirm_label(&code, 9);
    assert!(reveal.contains('9') && !reveal.contains(&code.text));
    assert!(!private.contains(&code.text));
    code.conflict = true;
    assert!(!still_selected(&code, &code.text, None));
    assert_ne!(private, warning(&code).unwrap());
    assert_ne!(reveal, confirm_label(&code, 9));
    code.conflict = false;
    code.sensitive = false;
    assert!(warning(&code).is_none());
    assert_ne!(reveal, confirm_label(&code, 9));
}

#[test]
fn selecting_an_offscreen_number_cannot_be_overridden_by_a_stationary_pointer() {
    assert_eq!(destination("9", 0, 9), Some(8));
    assert_eq!(destination("down", 8, 9), Some(0));
    assert_eq!(destination("up", 0, 9), Some(8));
    assert_eq!(destination("9", 8, 9), Some(8));
    assert_eq!(destination("9", 0, 8), None);
    assert_eq!(destination("0", 0, 9), None);
    assert_eq!(destination("down", 0, 0), None);
    assert_eq!(destination("enter", 0, 9), None);
    let cursor = gpui::point(px(410.), px(156.));
    let mut choices = Choices {
        keyboard_at: Some(cursor),
        ..Default::default()
    };
    assert!(!choices.pointer_moved(cursor));
    assert!(!choices.pointer_moved(cursor));
    assert!(choices.pointer_moved(gpui::point(px(411.), px(156.))));
    assert!(choices.pointer_moved(cursor));
}
