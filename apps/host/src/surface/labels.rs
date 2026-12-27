//! Text and watermarks share the object history and the same UTF-16 input path.
use super::*;

fn local(a: Area, p: Pt) -> Pt {
    (p.0.clamp(a.x, a.x + a.w - 1), p.1.clamp(a.y, a.y + a.h - 1))
}

fn clamp_label(r: &mut Area, crop: Area) {
    r.x = r.x.clamp(crop.x, crop.x + (crop.w - r.w).max(0));
    r.y = r.y.clamp(crop.y, crop.y + (crop.h - r.h).max(0));
}

pub(super) fn font(height: i32, bold: bool) -> HFONT {
    unsafe {
        CreateFontW(
            -height.clamp(6, 512),
            0,
            0,
            0,
            if bold { 700 } else { 400 },
            0,
            0,
            0,
            DEFAULT_CHARSET.into(),
            0,
            0,
            ANTIALIASED_QUALITY.into(),
            0,
            w!("Microsoft YaHei UI"),
        )
    }
}

impl Editor {
    pub(in crate::surface) fn begin_text(&mut self, a: Area, p: Pt, another: bool) {
        self.pending = None;
        let p = local(a, p);
        if !another {
            self.selected = self.items.iter().rposition(|item| {
                let r = item.rect;
                item.tool == Tool::Text
                    && (r.x..r.x + r.w).contains(&p.0)
                    && (r.y..r.y + r.h).contains(&p.1)
            });
        } else {
            self.selected = None;
        }
        self.placing = Some(p);
    }

    pub(in crate::surface) fn place_text(
        &mut self,
        a: Area,
        p: Pt,
        done: bool,
        caption: &mut Vec<u16>,
    ) -> bool {
        let Some(press) = self.placing else {
            return false;
        };
        if done {
            self.placing = None;
            caption.clear();
            let release = local(a, p);
            if let Some(i) = self.selected {
                let mut rect = self.items[i].rect;
                rect.x += release.0 - press.0;
                rect.y += release.1 - press.1;
                clamp_label(&mut rect, a);
                if release != press && rect != self.items[i].rect {
                    let mut item = self.items[i].clone();
                    item.rect = rect;
                    self.commit(Edit::Replace(i, item));
                }
                let item = &self.items[i];
                self.text_origin = Some((item.rect.x, item.rect.y));
                caption.extend_from_slice(&item.text);
            } else {
                self.text_origin = Some(release);
            }
        }
        true
    }

    pub(in crate::surface) fn text(&mut self, caption: &mut Vec<u16>, key: usize) {
        if self.busy() {
            return;
        }
        let Ok(unit) = u16::try_from(key) else { return };
        let high = self.pending.take();
        let tool = if self.tool == Tool::Watermark {
            Tool::Watermark
        } else {
            Tool::Text
        };
        let editing = self.selected.filter(|&i| self.items[i].tool == tool);
        let mut next = if tool == Tool::Watermark {
            self.watermark
                .as_ref()
                .map(|item| {
                    item.text
                        .strip_suffix(self.watermark_suffix.as_slice())
                        .unwrap_or(&item.text)
                        .to_vec()
                })
                .unwrap_or_default()
        } else {
            editing
                .map(|i| self.items[i].text.clone())
                .unwrap_or_default()
        };
        match unit {
            8 => {
                if high.is_some() || next.is_empty() {
                    return;
                }
                let text = String::from_utf16_lossy(&next);
                let Some(last) = text.graphemes(true).next_back() else {
                    return;
                };
                next.truncate(next.len() - last.encode_utf16().count());
            }
            0xd800..=0xdbff => {
                self.pending = Some(unit);
                return;
            }
            0xdc00..=0xdfff => {
                let Some(high) = high else { return };
                next.extend([high, unit]);
            }
            0..=31 | 127 => return,
            _ => next.push(unit),
        }
        if next.len() > MAX_TEXT {
            self.status = Some("文字已满，无法继续输入");
            return;
        }
        let mut item = editing.map(|i| self.items[i].clone()).unwrap_or_else(|| {
            let mut shape = Shape::new(
                tool,
                self.drawing_style(),
                self.text_origin.unwrap_or((6, 6)),
            );
            shape.rect.h = shape.style.text_size();
            shape
        });
        item.text = next.clone();
        if tool == Tool::Watermark {
            item.text.extend_from_slice(&self.watermark_suffix);
            self.watermark = (!item.text.is_empty()).then_some(item);
            *caption = next;
            return;
        }
        let edit = match editing {
            Some(i) if next.is_empty() => {
                self.text_origin = Some((item.rect.x, item.rect.y));
                Edit::Remove(i)
            }
            Some(i) => Edit::Replace(i, item),
            None => Edit::Insert(self.items.len(), item),
        };
        if self.commit(edit) {
            *caption = next;
        }
    }

    pub(super) fn caret(&self, a: Area) -> RECT {
        let (mut x, mut y) = self.text_origin.unwrap_or((a.x + 6, a.y + 6));
        let mut height = self.drawing_style().text_size();
        if let Some(item) = self.current().filter(|s| s.tool == Tool::Text) {
            x = item.rect.x + item.rect.w;
            y = item.rect.y;
            height = item.rect.h;
        }
        x = x.min(a.x + a.w - 2);
        y = y.min(a.y + (a.h - height).max(0));
        RECT {
            left: x,
            top: y,
            right: x + 2,
            bottom: y + height,
        }
    }
}

impl Canvas {
    pub(in crate::surface) fn text_caret(&self) -> Option<RECT> {
        (self.editing && !self.pinned).then(|| self.view_point(self.editor.caret(self.selection)))
    }

    pub(in crate::surface) fn type_label(&mut self, key: usize) {
        if self.editor.busy() || self.editor.sampling.is_some() {
            return;
        }
        let a = self.selection;
        if !matches!(self.editor.tool, Tool::Watermark | Tool::Text) {
            if key == 8 {
                return;
            }
            if self.editor.current().is_some_and(|s| s.tool == Tool::Text) {
                self.editor.tool = Tool::Text;
                self.editor.style = Style::load(Tool::Text);
            } else {
                self.editor.pick(Tool::Text);
            }
        }
        if self.editor.selected.is_none() {
            self.caption.clear();
        }
        self.editor.text_origin.get_or_insert((a.x + 6, a.y + 6));
        self.editor.text(&mut self.caption, key);
        if let Some(item) = &mut self.editor.watermark {
            item.rect = a;
            self.editor.status = Some("回车应用水印    Esc 取消");
            return;
        }
        self.measure_label();
    }

    pub(super) fn measure_label(&mut self) {
        let a = self.selection;
        let Some(index) = self.editor.selected else {
            return;
        };
        let item = &mut self.editor.items[index];
        if item.tool != Tool::Text {
            return;
        }
        let mut extent = SIZE::default();
        unsafe {
            let font = font(item.style.text_size(), item.style.bold);
            if font.is_null() {
                return;
            }
            let old = SelectObject(self.dc, font);
            let ok = !old.is_null()
                && GetTextExtentPoint32W(
                    self.dc,
                    item.text.as_ptr(),
                    item.text.len() as i32,
                    &mut extent,
                ) != 0;
            if !old.is_null() {
                SelectObject(self.dc, old);
            }
            DeleteObject(font);
            if !ok {
                return;
            }
        }
        let r = &mut item.rect;
        r.w = extent.cx.max(1);
        r.h = extent.cy.max(1);
        item.base.w = r.w;
        item.base.h = r.h;
        clamp_label(r, a);
        if r.w > a.w || r.h > a.h {
            self.editor.status = Some("超出选区的文字不会保存");
        }
    }
}
