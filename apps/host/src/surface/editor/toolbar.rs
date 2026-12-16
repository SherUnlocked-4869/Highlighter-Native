use super::*;

const TOOLS: &[(Action, &str)] = &[
    (Action::Pick(Tool::Select), "选择"),
    (Action::Pick(Tool::Box), "矩形"),
    (Action::Pick(Tool::Ellipse), "椭圆"),
    (Action::Pick(Tool::Arrow), "箭头"),
    (Action::Pick(Tool::Line), "直线"),
    (Action::Pick(Tool::Pen), "画笔"),
    (Action::Pick(Tool::Highlight), "高亮"),
    (Action::Pick(Tool::Mosaic), "马赛克"),
    (Action::Pick(Tool::Mask), "遮挡"),
    (Action::Pick(Tool::Text), "文字"),
    (Action::Pick(Tool::Serial), "序号"),
    (Action::Pick(Tool::Watermark), "水印"),
    (Action::Pick(Tool::Lens), "放大镜"),
    (Action::Sample, "取色"),
    (Action::Palette, "颜色"),
    (Action::Width(2), "2"),
    (Action::Width(4), "4"),
    (Action::Width(8), "8"),
    (Action::Undo, "撤销"),
    (Action::Redo, "重做"),
    (Action::Long, "长截图"),
    (Action::Qr, "二维码识别"),
    (Action::Table, "表格"),
    (Action::Ocr, "识字"),
    (Action::Translate, "翻译"),
    (Action::Document, "文档识别…"),
    (Action::ConvertMenu, "图片转文档"),
    (Action::Arrange, "层级"),
    (Action::Delete, "删除"),
    (Action::Collect, "收图"),
    (Action::Recognize, "收录识字"),
    (Action::Pdf, "PDF"),
];
const OUTPUT: &[(Action, &str)] = &[
    (Action::Pin, "贴图"),
    (Action::LivePin, "实时贴图"),
    (Action::Save, "保存"),
    (Action::OutputStyle, "成品样式"),
    (Action::Copy, "复制"),
    (Action::Close, "关闭"),
];
const COLORS: &[(Action, &str)] = &[
    (Action::Color(0x303bff), "红色    #FF3B30"),
    (Action::Color(0x0095ff), "橙色    #FF9500"),
    (Action::Color(0x00ccff), "黄色    #FFCC00"),
    (Action::Color(0x59c734), "绿色    #34C759"),
    (Action::Color(0xff8716), "蓝色    #1687FF"),
    (Action::Color(0x111111), "黑色    #111111"),
    (Action::Color(0xffffff), "白色    #FFFFFF"),
];

fn width(label: &str) -> i32 {
    match label.chars().count() {
        1 => 30,
        2 => 50,
        3 => 68,
        _ => 88,
    }
}

fn strip(screen: Area, picker: bool) -> (Vec<(Action, &'static str)>, Vec<(Action, &'static str)>) {
    let mut tools: Vec<_> = TOOLS
        .iter()
        .copied()
        .filter(|(a, _)| picker || *a != Action::Sample)
        .collect();
    let mut remaining = screen.w - 16 - OUTPUT.iter().map(|(_, s)| width(s)).sum::<i32>();
    remaining -= width("更多");
    let mut overflow = Vec::new();
    if tools.iter().map(|(_, s)| width(s)).sum::<i32>() > remaining {
        let split = tools
            .iter()
            .take_while(|(_, s)| {
                remaining -= width(s);
                remaining >= 0
            })
            .count();
        overflow = tools.split_off(split);
    }
    overflow.push((Action::Split, "拆图…"));
    tools.push((Action::More, "更多"));
    tools.extend_from_slice(OUTPUT);
    (tools, overflow)
}

fn layout(
    a: Area,
    screen: Area,
    picker: bool,
) -> impl Iterator<Item = (Action, &'static str, RECT)> {
    let (tools, _) = strip(screen, picker);
    let total = tools.iter().map(|(_, s)| width(s)).sum::<i32>();
    let x = (a.x + a.w - total).clamp(8, (screen.w - total - 8).max(8));
    let y = if a.y + a.h + 56 <= screen.h {
        a.y + a.h + 8
    } else if a.y >= 56 {
        a.y - 48
    } else {
        (screen.h - 48).max(0)
    };
    tools.into_iter().scan(x, move |left, (action, label)| {
        let r = RECT {
            left: *left,
            top: y,
            right: *left + width(label),
            bottom: y + 40,
        };
        *left = r.right;
        Some((action, label, r))
    })
}

#[cfg(test)]
pub(in crate::surface) fn buttons(
    a: Area,
    screen: Area,
) -> impl Iterator<Item = (Action, &'static str, RECT)> {
    layout(a, screen, true)
}

impl Editor {
    fn active(&self, action: Action) -> bool {
        let style = self.current().map_or(self.style, |item| item.style);
        match action {
            Action::Pick(t) => !self.sampling && self.tool == t,
            Action::Sample => self.sampling,
            Action::OutputStyle => self.output.enabled,
            Action::Color(c) => style.color == c,
            Action::Width(w) => style.width == w,
            _ => false,
        }
    }

    fn disabled(&self, action: Action) -> bool {
        match action {
            Action::Undo => self.cursor == 0,
            Action::Redo => self.redo.is_empty(),
            Action::Arrange | Action::Delete => self.selected.is_none(),
            _ => transfer(action) && session::waiting(),
        }
    }
}

fn popup(hwnd: HWND, choices: &[(Action, &str)]) {
    if !session::foreground(hwnd) {
        return;
    }
    unsafe {
        let m = CreatePopupMenu();
        if m.is_null() {
            return;
        }
        let token = CANVASES.with_borrow(|all| {
            let c = all.get(&hwnd)?;
            for (i, &(action, label)) in choices.iter().enumerate() {
                let flags = if c.editor.disabled(action) {
                    MF_GRAYED
                } else if c.editor.active(action) {
                    MF_CHECKED
                } else {
                    MF_STRING
                };
                AppendMenuW(m, flags, 1 + i, wide(label).as_ptr());
            }
            Some(c.bmp)
        });
        let mut p = POINT::default();
        GetCursorPos(&mut p);
        let choice = TrackPopupMenu(
            m,
            TPM_RETURNCMD | TPM_WORKAREA,
            p.x,
            p.y,
            0,
            hwnd,
            std::ptr::null(),
        );
        DestroyMenu(m);
        if choice > 0
            && session::foreground(hwnd)
            && CANVASES.with_borrow(|all| {
                all.get(&hwnd)
                    .is_some_and(|c| !c.pinned && Some(c.bmp) == token)
            })
            && let Some(&(action, _)) = choices.get(choice as usize - 1)
        {
            execute(hwnd, action);
        }
    }
}

pub(in crate::surface) fn menu(hwnd: HWND, action: Action) {
    match action {
        Action::Palette => popup(hwnd, COLORS),
        Action::ConvertMenu => popup(
            hwnd,
            &[
                (Action::Convert(false), "转为 Markdown"),
                (Action::Convert(true), "转为 HTML"),
            ],
        ),
        Action::Arrange => popup(
            hwnd,
            &[
                (Action::Layer(2048), "置于顶层"),
                (Action::Layer(1), "上移一层"),
                (Action::Layer(-1), "下移一层"),
                (Action::Layer(-2048), "置于底层"),
            ],
        ),
        Action::More => {
            let overflow = CANVASES.with_borrow(|all| {
                all.get(&hwnd)
                    .map(|c| strip(c.screen, c.editor.show_picker).1)
            });
            if let Some(items) = overflow {
                popup(hwnd, &items);
            }
        }
        _ => {}
    }
}

pub(in crate::surface) fn pin_menu(hwnd: HWND) {
    popup(
        hwnd,
        &[
            (Action::Pin, "贴图"),
            (Action::PinCopy, "贴图并复制"),
            (Action::Split, "拆图…"),
        ],
    );
}

impl Canvas {
    pub(in crate::surface) fn strip_bounds(&self) -> Option<Area> {
        if self.editor.hide_tools {
            return None;
        }
        let mut buttons = layout(self.image_view(), self.screen, self.editor.show_picker);
        let (_, _, first) = buttons.next()?;
        let right = buttons.last().map_or(first.right, |(_, _, r)| r.right);
        Some(Area {
            x: first.left,
            y: first.top,
            w: right - first.left,
            h: first.bottom - first.top,
        })
    }
    pub(in crate::surface) fn style_anchor(&self) -> Option<RECT> {
        layout(self.image_view(), self.screen, self.editor.show_picker)
            .find_map(|(action, _, r)| (action == Action::OutputStyle).then_some(r))
    }

    pub(in crate::surface) fn button(&self, (x, y): Pt) -> Option<Action> {
        if self.pinned {
            return self.editor.recognition.button(self.screen, (x, y));
        }
        if !self.editing || self.editor.hide_tools {
            return None;
        }
        layout(self.image_view(), self.screen, self.editor.show_picker).find_map(
            |(action, _, r)| {
                ((r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y)).then_some(action)
            },
        )
    }

    pub(in crate::surface) fn toolbar(&self, dc: HDC) {
        if self.pinned || !self.editing || self.editor.hide_tools || self.editor.adjusting.is_some()
        {
            return;
        }
        unsafe {
            let saved = SaveDC(dc);
            if saved == 0 {
                return;
            }
            dib::select_caption_font(dc);
            SetBkMode(dc, TRANSPARENT as _);
            for (action, label, mut r) in
                layout(self.image_view(), self.screen, self.editor.show_picker)
            {
                let selected = self.editor.active(action)
                    || (action == Action::OutputStyle && self.output_panel.is_some());
                SetDCBrushColor(
                    dc,
                    if selected {
                        0x47c8ff
                    } else if action == Action::Copy {
                        0xbc5619
                    } else {
                        0x35271c
                    },
                );
                FillRect(dc, &r, GetStockObject(DC_BRUSH));
                SetTextColor(
                    dc,
                    if selected {
                        0x35271c
                    } else if self.editor.disabled(action) {
                        0x978674
                    } else {
                        0xffffff
                    },
                );
                let mut label = wide(label);
                DrawTextW(
                    dc,
                    label.as_mut_ptr(),
                    -1,
                    &mut r,
                    DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
                );
                if action == Action::Palette {
                    SetDCBrushColor(
                        dc,
                        self.editor
                            .current()
                            .map_or(self.editor.style.color, |item| item.style.color),
                    );
                    r.top = r.bottom - 5;
                    FillRect(dc, &r, GetStockObject(DC_BRUSH));
                }
            }
            if self.editor.sampling
                && let Some(((x, y), color)) = self.editor.sample
            {
                let label = wide(&format!(
                    "{}   RGB({}, {}, {})   Enter 复制",
                    hex(color),
                    color & 255,
                    (color >> 8) & 255,
                    (color >> 16) & 255
                ));
                SetBkMode(dc, OPAQUE as _);
                SetBkColor(dc, 0x302118);
                SetTextColor(dc, 0xffffff);
                TextOutW(
                    dc,
                    (x + 18).min(self.screen.w - 370).max(0),
                    if y > 50 { y - 34 } else { y + 24 },
                    label.as_ptr(),
                    label.len() as i32 - 1,
                );
            }
            RestoreDC(dc, saved);
        }
    }
}

pub(in crate::surface) fn hex(color: u32) -> String {
    format!(
        "#{:02X}{:02X}{:02X}",
        color & 255,
        (color >> 8) & 255,
        (color >> 16) & 255
    )
}
