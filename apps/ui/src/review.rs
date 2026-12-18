//! A short-lived, virtualized paragraph editor owned by a single pin.
//! Pipe readers sleep until an action or a new paragraph arrives.
use super::*;
use crate::home::panel_color as rgb;
use platform_win::{locale::tr, tr_format};
use gpui::{AnyElement, KeyDownEvent, ListOffset, WeakEntity};
use highlighter_host::comparison::{Request, Row, Update};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::*,
    System::DataExchange::GetClipboardSequenceNumber,
    UI::WindowsAndMessaging::*,
};

fn options(cx: &App, [left, top, right, bottom]: [i32; 4]) -> Option<WindowOptions> {
    let rect = RECT {
        left,
        top,
        right,
        bottom,
    };
    let monitor = unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST) };
    let display = cx
        .displays()
        .into_iter()
        .find(|d| u64::from(d.id()) == monitor as u64)
        .or_else(|| home::display(cx))?;
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let scale = if unsafe { GetMonitorInfoW(monitor, &mut info) } != 0 {
        (info.rcMonitor.right - info.rcMonitor.left) as f32 / f32::from(display.bounds().size.width)
    } else {
        1.
    };
    let area = display.visible_bounds();
    let width = px(380.).min(area.size.width);
    let height = px(660.).min(area.size.height);
    let after = px(right as f32 / scale) + px(8.);
    let before = px(left as f32 / scale) - width - px(8.);
    let x = if after + width <= area.right() {
        after
    } else if before >= area.left() {
        before
    } else {
        area.right() - width
    };
    let y = px(top as f32 / scale)
        .max(area.top())
        .min(area.bottom() - height);
    Some(WindowOptions {
        display_id: Some(display.id()),
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            gpui::point(x.max(area.left()).min(area.right() - width), y),
            size(width, height),
        ))),
        window_min_size: Some(size(px(318.).min(width), px(280.).min(height))),
        titlebar: Some(TitlebarOptions {
            title: Some("双语对照".into()),
            ..Default::default()
        }),
        ..Default::default()
    })
}

pub(super) fn launch() {
    let Ok((mut input, mut output)) = platform_win::session::paragraph_editor() else {
        return;
    };
    let Ok(Update::Open {
        owner,
        rect,
        active,
        items,
    }) = Update::receive(&mut input)
    else {
        return;
    };
    if items.len() > 2048 || active >= items.len() || unsafe { IsWindow(owner as HWND) } == 0 {
        return;
    }
    let (commands, queue) = async_channel::bounded::<Request>(8);
    let (send, updates) = async_channel::bounded::<Update>(8);
    if std::thread::Builder::new()
        .name("review-read".into())
        .spawn(move || {
            while let Ok(event) = Update::receive(&mut input) {
                if send.send_blocking(event).is_err() {
                    break;
                }
            }
        })
        .is_err()
    {
        return;
    }
    if std::thread::Builder::new()
        .name("review-write".into())
        .spawn(move || {
            while let Ok(action) = queue.recv_blocking() {
                if action.send(&mut output).is_err() {
                    break;
                }
            }
        })
        .is_err()
    {
        return;
    }
    gpui_platform::application().run(move |cx: &mut App| {
        input::bind(cx);
        let Some(options) = options(cx, rect) else {
            cx.quit();
            return;
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let window = cx.open_window(options, move |w, cx| {
            if let Some(hwnd) = home::handle(w) {
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, owner as isize);
                    let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
                    SetWindowLongW(hwnd, GWL_STYLE, (style & !WS_MAXIMIZEBOX) as i32);
                    let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                    SetWindowLongW(hwnd, GWL_EXSTYLE, (ex & !WS_EX_APPWINDOW) as i32);
                }
            }
            cx.new(|cx: &mut Context<Review>| {
                window_frame::install(w, cx, Some("双语对照"));
                let focus = cx.focus_handle();
                w.focus(&focus, cx);
                let list = ListState::new(items.len(), ListAlignment::Top, px(180.));
                list.scroll_to(ListOffset {
                    item_ix: active,
                    offset_in_item: px(0.),
                });
                cx.spawn_in(w, async move |this, cx| {
                    while let Ok(event) = updates.recv().await {
                        if this
                            .update_in(cx, |view, w, cx| view.receive(event, w, cx))
                            .is_err()
                        {
                            return;
                        }
                    }
                    let _ = this.update_in(cx, |_, w, _| w.remove_window());
                })
                .detach();
                Review {
                    focus,
                    list,
                    active,
                    items,
                    commands,
                    edit: None,
                    status: String::new(),
                }
            })
        });
        cx.spawn(async move |cx| {
            if window.await.is_ok() {
                cx.update(|cx| cx.activate(true));
            } else {
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

struct Edit {
    index: usize,
    input: Entity<input::TextInput>,
    saving: bool,
}
struct Review {
    focus: FocusHandle,
    list: ListState,
    active: usize,
    items: Vec<Row>,
    commands: async_channel::Sender<Request>,
    edit: Option<Edit>,
    status: String,
}
#[derive(Clone, Copy)]
enum Op {
    Focus,
    Source,
    Translation,
    Edit,
    Save,
    Cancel,
    Retry,
    Restore,
}
impl Review {
    fn receive(&mut self, event: Update, w: &mut Window, cx: &mut Context<Self>) {
        match event {
            Update::Focus(index) if index < self.items.len() => {
                self.active = index;
                self.list.scroll_to_reveal_item(index);
                if let Some(hwnd) = home::handle(w) {
                    unsafe {
                        if IsIconic(hwnd) != 0 {
                            ShowWindow(hwnd, SW_RESTORE);
                        }
                    }
                }
                w.activate_window();
            }
            Update::Changed {
                index,
                item,
                error,
                saved,
            } if index < self.items.len() => {
                self.items[index] = item;
                self.list.remeasure_items(index..index + 1);
                self.status = error.unwrap_or_default();
                if self
                    .edit
                    .as_ref()
                    .is_some_and(|e| e.index == index && e.saving)
                {
                    if saved {
                        self.dismiss(w, cx);
                    } else if let Some(edit) = &mut self.edit {
                        edit.saving = false;
                        w.focus(&edit.input.focus_handle(cx), cx);
                    }
                }
            }
            _ => return,
        }
        cx.notify();
    }

    fn submit(&mut self, action: Request) -> bool {
        self.status.clear();
        if self.commands.try_send(action).is_err() {
            self.status = "操作未完成".into();
            return false;
        }
        true
    }

    fn copy(&mut self, text: String, cx: &mut Context<Self>) {
        let previous = unsafe { GetClipboardSequenceNumber() };
        if !text.is_empty() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        }
        self.status = if unsafe { GetClipboardSequenceNumber() } != previous {
            "已复制"
        } else {
            "操作未完成"
        }
        .into();
        cx.notify();
    }

    fn all(&mut self, which: usize, cx: &mut Context<Self>) {
        let blocks: Vec<String> = self
            .items
            .iter()
            .map(|row| match which {
                0 => row.source.clone(),
                1 => row.translation.clone(),
                _ => format!(
                    "{}\r\n{}",
                    row.source,
                    if row.translation.is_empty() {
                        tr("待翻译")
                    } else {
                        &row.translation
                    }
                ),
            })
            .filter(|s| !s.is_empty())
            .collect();
        self.copy(blocks.join("\r\n\r\n"), cx);
    }

    fn dismiss(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(edit) = self.edit.take() {
            self.list.remeasure_items(edit.index..edit.index + 1);
        }
        w.focus(&self.focus, cx);
        cx.notify();
    }

    fn act(&mut self, index: usize, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(index) else {
            return;
        };
        let locked = self.edit.as_ref().is_some_and(|e| e.saving);
        match op {
            Op::Focus => {
                if self.submit(Request::Focus(index)) {
                    self.active = index;
                }
            }
            Op::Source => self.copy(item.source.clone(), cx),
            Op::Translation if !item.translation.is_empty() => {
                self.copy(item.translation.clone(), cx)
            }
            Op::Edit if !item.busy && !locked => {
                let text = item.translation.clone();
                self.dismiss(w, cx);
                let input = input::field(cx, w, "编辑译文", "", 1, text);
                input.update(cx, |field, _| field.multiline(5));
                w.focus(&input.focus_handle(cx), cx);
                self.edit = Some(Edit {
                    index,
                    input,
                    saving: false,
                });
                self.list.remeasure_items(index..index + 1);
                self.status.clear();
            }
            Op::Save if !locked => {
                let Some(edit) = self.edit.as_ref().filter(|e| e.index == index) else {
                    return;
                };
                let field = edit.input.read(cx);
                if field.composing() {
                    return;
                }
                let text = field.query().to_owned();
                if text.trim().is_empty()
                    || text.encode_utf16().count() > 24000
                    || text.contains('\0')
                {
                    self.status = "请输入 1 至 24000 个字符的译文".into();
                } else if self.submit(Request::Edit(index, text)) {
                    if let Some(edit) = &mut self.edit {
                        edit.saving = true;
                    }
                    w.focus(&self.focus, cx);
                }
            }
            Op::Cancel if !locked => self.dismiss(w, cx),
            Op::Retry if !item.busy => {
                if self.submit(Request::Retry(index)) {
                    self.items[index].busy = true;
                }
            }
            Op::Restore if !item.busy => {
                self.submit(Request::Restore(index));
            }
            _ => return,
        }
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let mods = e.keystroke.modifiers;
        if let Some(edit) = &self.edit {
            if edit.input.read(cx).composing() {
                return;
            }
            let index = edit.index;
            match e.keystroke.key.as_str() {
                "escape" => self.act(index, Op::Cancel, w, cx),
                "enter" if mods.control => self.act(index, Op::Save, w, cx),
                _ => return,
            }
        } else if e.keystroke.key == "escape" {
            w.remove_window();
        } else {
            return;
        }
        cx.stop_propagation();
    }

    fn card(&self, i: usize, owner: &WeakEntity<Self>) -> AnyElement {
        let Some(item) = self.items.get(i) else {
            return div().into_any_element();
        };
        let button = |label: &'static str, op: Op, enabled: bool| {
            let weak = owner.clone();
            home::control((label, i), label, false)
                .h(px(25.))
                .px(px(7.))
                .rounded_sm()
                .when(!enabled, |v| v.opacity(0.5).cursor_default())
                .when(enabled, |v| {
                    v.on_click(move |_, w, cx| {
                        let _ = weak.update(cx, |this, cx| this.act(i, op, w, cx));
                    })
                })
        };
        let weak = owner.clone();
        let number = div()
            .id(("paragraph", i))
            .role(Role::Button)
            .aria_label(tr_format!("查看第 {} 段", "Show paragraph {}", "檢視第 {} 段", i + 1))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .min_w(px(26.))
            .h(px(25.))
            .px(px(5.))
            .rounded_sm()
            .bg(rgb(if self.active == i { 0xe5f1ff } else { 0xf4f6f9 }))
            .text_color(if self.active == i { home::selected_text() } else { rgb(0x154e87) })
            .border_1()
            .border_color(rgb(0xc5d8ee))
            .text_size(px(13.))
            .child((i + 1).to_string())
            .on_click(move |_, w, cx| {
                let _ = weak.update(cx, |this, cx| this.act(i, Op::Focus, w, cx));
            });
        let mut card = div()
            .flex()
            .flex_col()
            .w_full()
            .p(px(10.))
            .gap(px(8.))
            .border_1()
            .border_color(rgb(if self.active == i { 0x1686e5 } else { 0xd5dce5 }))
            .rounded_md()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(number)
                    .when(item.edited, |v| v.child(home::note("已编辑"))),
            )
            .child(
                div()
                    .w_full()
                    .text_size(px(14.))
                    .line_height(px(21.))
                    .child(item.source.clone()),
            );
        let mut actions = div().flex().flex_wrap().gap(px(5.));
        if let Some(editor) = self.edit.as_ref().filter(|e| e.index == i) {
            card = card.child(editor.input.clone());
            actions = actions
                .child(button("保存修改", Op::Save, !editor.saving))
                .child(button("取消修改", Op::Cancel, !editor.saving));
        } else {
            let text = if item.translation.is_empty() {
                tr("待翻译").to_owned()
            } else {
                item.translation.clone()
            };
            card = card.child(
                div()
                    .w_full()
                    .text_size(px(16.))
                    .line_height(px(25.6))
                    .when(item.translation.is_empty(), |v| v.text_color(rgb(0x64748b)))
                    .child(text),
            );
            actions = actions
                .child(button("复制原文", Op::Source, true))
                .child(button(
                    "复制译文",
                    Op::Translation,
                    !item.translation.is_empty(),
                ))
                .child(button("编辑译文", Op::Edit, !item.busy));
            if item.edited || item.translation.is_empty() {
                actions = actions.child(button("翻译此段", Op::Retry, !item.busy));
            }
            if item.restorable {
                actions = actions.child(button("恢复手改译文", Op::Restore, !item.busy));
            }
        }
        div()
            .w_full()
            .px(px(12.))
            .pb(px(12.))
            .child(card.child(actions))
            .into_any_element()
    }
}

impl Render for Review {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::palette::Palette::current(w);
        let weak = cx.entity().downgrade();
        let mut toolbar = div().flex().flex_wrap().gap(px(5.));
        for (i, label) in ["全部原文", "全部译文", "复制双语", "关闭"]
            .into_iter()
            .enumerate()
        {
            toolbar = toolbar.child(
                home::control(("all", i), label, false)
                    .px(px(8.))
                    .h(px(26.))
                    .rounded_sm()
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if i == 3 {
                            w.remove_window();
                        } else {
                            this.all(i, cx);
                        }
                    })),
            );
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .font_family("Microsoft YaHei UI")
            .bg(rgb(0xffffff))
            .font_family("Segoe UI Variable Text")
            .text_color(rgb(0x192330))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .p(px(12.))
                    .gap(px(6.))
                    .border_b_1()
                    .border_color(rgb(0xd3dae4))
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(tr("双语对照")),
                    )
                    .child(toolbar)
                    .child(
                        div()
                            .h(px(18.))
                            .text_size(px(13.))
                            .text_color(rgb(0x465d79))
                            .child(tr(&self.status).to_owned()),
                    ),
            )
            .child(
                div().flex_1().min_h_0().pt(px(12.)).child(
                    list(self.list.clone(), move |i, _, cx| {
                        let Some(view) = weak.upgrade() else {
                            return div().into_any_element();
                        };
                        view.read(cx).card(i, &weak)
                    })
                    .size_full(),
                ),
            )
    }
}
