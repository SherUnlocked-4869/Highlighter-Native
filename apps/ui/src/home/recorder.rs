use platform_win::locale::tr;
use super::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
mod diagnostics;

fn key_code(key: &str) -> Option<u16> {
    let bytes = key.as_bytes();
    if let [byte] = bytes
        && byte.is_ascii_alphanumeric()
    {
        return Some(byte.to_ascii_uppercase() as u16);
    }
    if let Some(n) = key
        .strip_prefix('f')
        .and_then(|s| s.parse::<u16>().ok())
        .filter(|n| (1..=24).contains(n))
    {
        return Some(VK_F1 + n - 1);
    }
    Some(match key {
        "pageup" => VK_PRIOR,
        "pagedown" => VK_NEXT,
        "left" => VK_LEFT,
        "right" => VK_RIGHT,
        "up" => VK_UP,
        "down" => VK_DOWN,
        "home" => VK_HOME,
        "end" => VK_END,
        "space" => VK_SPACE,
        "enter" => VK_RETURN,
        "tab" => VK_TAB,
        "backspace" => VK_BACK,
        "delete" => VK_DELETE,
        "insert" => VK_INSERT,
        "printscreen" | "print-screen" => VK_SNAPSHOT,
        "volumeup" => VK_VOLUME_UP,
        "volumedown" => VK_VOLUME_DOWN,
        "volumemute" => VK_VOLUME_MUTE,
        "mediaplaypause" => VK_MEDIA_PLAY_PAUSE,
        "medianexttrack" => VK_MEDIA_NEXT_TRACK,
        "mediaprevioustrack" => VK_MEDIA_PREV_TRACK,
        "mediastop" => VK_MEDIA_STOP,
        ";" | ":" => VK_OEM_1,
        "=" | "+" => VK_OEM_PLUS,
        "," | "<" => VK_OEM_COMMA,
        "-" | "_" => VK_OEM_MINUS,
        "." | ">" => VK_OEM_PERIOD,
        "/" | "?" => VK_OEM_2,
        "~" | "\x60" => VK_OEM_3,
        "[" | "{" => VK_OEM_4,
        "\\" | "|" => VK_OEM_5,
        "]" | "}" => VK_OEM_6,
        "'" | "\"" => VK_OEM_7,
        _ => return None,
    })
}

impl Home {
    pub(super) fn cancel_recording(&mut self, w: &Window) {
        if self.recording.take().is_some() {
            Self::request(w, END_RECORD);
        }
    }
    fn save_key(&mut self, index: usize, code: u32, w: &Window, cx: &mut Context<Self>) {
        self.cancel_recording(w);
        let answer = Self::request(w, SHORTCUT_SET | ((code as usize) << 8) | index);
        self.message = if answer == 0 {
            Some("快捷键未修改")
        } else if answer & SHORTCUT_REJECTED != 0 {
            Some(if answer & (1 << 32) != 0 {
                "原快捷键无法恢复，请重新录入"
            } else {
                "新快捷键不可用，已保留原设置"
            })
        } else if answer & (1 << 34) != 0 {
            Some("无法保存，仅本次运行有效")
        } else if answer & (1 << 32) != 0 {
            Some("快捷键冲突或不可用，请重新录入")
        } else {
            self.receipt.confirm(if code == 0 { "快捷键已清除" } else { "快捷键已更新" }, cx);
            None
        };
        if answer != 0 {
            self.keys[index] = answer & !SHORTCUT_REJECTED;
            self.key_labels[index] = chord(answer as u32).into();
            if !self.search_query.is_empty() {
                self.refresh_hits(true);
            }
        }
        self.settings_sync.edited();
        self.refresh(w, cx);
        cx.notify();
    }
    pub(super) fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        if self.delay.is_some() {
            // The modal owns focus, IME and submission.
            return;
        }
        if let Some(i) = self.recording {
            cx.stop_propagation();
            if e.is_held
                || matches!(
                    key,
                    "control"
                        | "ctrl"
                        | "shift"
                        | "alt"
                        | "platform"
                        | "win"
                        | "process"
                        | "unidentified"
                        | ""
                )
            {
                return;
            }
            if key == "escape" {
                self.cancel_recording(w);
                self.message = None;
                cx.notify();
                return;
            }
            let mods = (m.control as u32) * MOD_CONTROL
                | (m.shift as u32) * MOD_SHIFT
                | (m.alt as u32) * MOD_ALT
                | (m.platform as u32) * MOD_WIN;
            let code = key_code(key).map(|vk| ((vk as u32) << 16) | mods);
            if KEY_COMMANDS[i] == TODO_QUICK && key == "k" && m == gpui::Modifiers::control() {
                self.cancel_recording(w);
                self.message = Some("Ctrl+K 用于主窗搜索，请为快记待办选择其他快捷键");
                cx.notify();
                return;
            }
            if let Some(value) = code.filter(|v| valid_chord(*v)) {
                self.save_key(i, value, w, cx);
            } else {
                self.cancel_recording(w);
                self.message = Some("请使用组合键或功能键。Ctrl+Shift+F10 用于恢复穿透贴图。");
                cx.notify();
            }
            return;
        }
        if self.drawer && self.drawer_key(e, w, cx) {
            cx.stop_propagation();
            return;
        }
        if self.page == TODO_PAGE && !self.drawer && self.todo.as_ref().is_some_and(|t|t.read(cx).child_keys()) {
            return;
        }
        if self.page == TODO_PAGE && !self.drawer
            && !self.search.focus_handle(cx).is_focused(w)
            && let Some(tasks) = &self.todo
            && tasks.update(cx, |page, cx| page.handle_key(e, w, cx))
        {
            cx.stop_propagation();
            return;
        }
        if self.page == 11 && !self.drawer
            && !self.search.focus_handle(cx).is_focused(w)
            && let Some(video) = &self.video_page
            && video.update(cx, |page, cx| page.handle_key(e, w, cx))
        {
            cx.stop_propagation();
            return;
        }
        if self.search.read(cx).composing() {
            return;
        }
        if key == "k" && m == gpui::Modifiers::control() {
            if !self.search.focus_handle(cx).is_focused(w) {
                self.search_return = w.focused(cx).map(|focus| focus.downgrade());
            }
            self.drawer = false;
            if self.page == 9 && let Some(usage) = &self.usage {
                usage.update(cx, |usage, cx| {
                    usage.dismiss_detail();
                    cx.notify();
                });
            }
            self.search
                .update(cx, |input, cx| input.focus_and_select_all(w, cx));
        } else if key == "escape" && self.favorite_draft.is_some()
            && !self.search.focus_handle(cx).is_focused(w)
        {
            self.finish_favorites(false, w, cx);
        } else if self.search.focus_handle(cx).is_focused(w) {
            match key {
                "escape" => {
                    self.search.update(cx, |field, cx| field.replace_all("", w, cx));
                    let target = self.search_return.take().and_then(|handle| handle.upgrade())
                        .filter(|focus| focus.is_rendered(w));
                    w.focus(target.as_ref().unwrap_or(&self.focus), cx);
                }
                "up" | "down" | "pageup" | "pagedown" if !self.hits.is_empty() => {
                    let n = self.hits.len();
                    let height = f32::from(self.results_scroll.bounds().size.height);
                    let step = ((height - 14.) / search::ROW_HEIGHT).floor().max(1.) as usize;
                    let next = match key {
                        "up" => (self.active + n - 1) % n,
                        "down" => (self.active + 1) % n,
                        "pageup" => self.active.saturating_sub(step),
                        _ => (self.active + step).min(n - 1),
                    };
                    self.select_hit(next);
                }
                "enter" if !self.hits.is_empty() => {
                    let hit = self.hits.get(self.active).copied().unwrap_or(self.hits[0]);
                    let hit = if m.shift { hit.alternate().unwrap_or(hit) } else { hit };
                    self.open_hit(hit.route.0, hit.route.1, hit.target(), w, cx);
                }
                _ => return,
            }
        } else {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }
    fn shortcut_hint(&self, i: usize) -> gpui::SharedString {
        if self.recording == Some(i) {
            return tr("请按组合键…").into();
        }
        self.shortcut_diagnosis(i).map_or_else(
            || tr(if self.settings_sync.reading() { "读取中…" } else { "无法读取快捷键" }).into(),
            |status| status.describe().into(),
        )
    }

    pub(super) fn shortcut(&self, cmd: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let i = KEY_COMMANDS
            .iter()
            .position(|&key| key == cmd)
            .expect("registered command");
        let recording = self.recording == Some(i);
        let status = self.shortcut_diagnosis(i);
        let conflict = !recording && status.is_some_and(|d| d.warning());
        let hint = self.shortcut_hint(i);
        let label = if recording {
            tr("请按组合键…").into()
        } else if status.is_none() {
            "—".into()
        } else {
            match self.key_labels[i].as_ref() {
                "未设置" => tr("未设置").into(),
                _ => self.key_labels[i].clone(),
            }
        };
        let field = div()
            .id(("shortcut", cmd))
            .debug_selector(move || format!("shortcut-key-{cmd}"))
            .track_focus(&self.key_focus[i])
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .min_h(px(if recording { 28. } else { 24. }))
            .py(px(2.))
            .min_w(px(58.))
            .px(px(7.))
            .border_1()
            .rounded(general::edge(6.))
            .text_size(px(11.5))
            .border_color(rgb(if conflict {
                0xc95753
            } else if recording {
                0x145ca4
            } else {
                0xdfe5ec
            }))
            .text_color(rgb(if conflict { 0xad342f } else { 0x244363 }))
            .bg(rgb(if conflict { 0xffedeb } else { 0xf3f6fa }))
            .when(recording, |d| d.shadow_sm());
        if status.is_none() {
            return field.role(Role::Status).aria_label(hint).cursor_default().child(label);
        }
        field.role(Role::Button)
            .aria_label(format!("{label} · {hint} · {}", tr("右键清除")))
            .tooltip(move |_, cx| cx.new(|_| crate::panel_chrome::Tooltip(hint.clone())).into())
            .cursor_pointer()
            .hover(|v| v.border_color(rgb(0x70869c)))
            .child(label)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, w, cx| {
                    cx.stop_propagation();
                    w.prevent_default();
                    if !this.shortcuts_readable() { return; }
                    this.save_key(i, 0, w, cx);
                }),
            )
            .on_click(cx.listener(move |this, _, w, cx| {
                cx.stop_propagation();
                if this.states & 128 != 0 || !this.shortcuts_readable() {
                    return;
                }
                this.cancel_recording(w);
                w.focus(&this.focus, cx);
                if Self::request(w, RECORD_KEY) != 0 {
                    this.settings_sync.edited();
                    this.recording = Some(i);
                    this.message = None;
                } else {
                    this.message = Some("暂时无法录入快捷键");
                }
                cx.notify();
            }))
    }
}
