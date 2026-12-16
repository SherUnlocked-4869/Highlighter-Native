//! Label origins are physical pixels relative to the selection. Committing a
//! placement costs one undo step regardless of the number of mouse moves.
use super::*;

const DEFAULT: Pt = (6, 6);

fn local(a: Area, p: Pt) -> Pt {
    ((p.0 - a.x).clamp(0, a.w - 1), (p.1 - a.y).clamp(0, a.h - 1))
}

fn bounds(dc: HDC, a: Area, origin: Option<Pt>, text: &[u16]) -> Option<RECT> {
    let mut extent = SIZE::default();
    let sample = if text.is_empty() { &[0x4e2d][..] } else { text };
    if unsafe { GetTextExtentPoint32W(dc, sample.as_ptr(), sample.len() as _, &mut extent) } == 0 {
        return None;
    }
    let (x, y) = origin.unwrap_or(DEFAULT);
    let left = a.x + x.min((a.w - extent.cx).max(0));
    let top = a.y + y.min((a.h - extent.cy).max(0));
    Some(RECT {
        left,
        top,
        right: left + if text.is_empty() { 0 } else { extent.cx },
        bottom: top + extent.cy,
    })
}

fn caret(a: Area, label: RECT) -> RECT {
    let left = label.right.min(a.x + a.w - 2);
    RECT {
        left,
        top: label.top,
        right: left + 2,
        bottom: label.bottom.min(a.y + a.h),
    }
}

fn write(dc: HDC, a: Area, at: Option<Pt>, text: &[u16]) -> Option<RECT> {
    let r = bounds(dc, a, at, text)?;
    if text.is_empty()
        || unsafe { TextOutW(dc, r.left, r.top, text.as_ptr(), text.len() as _) } != 0
    {
        Some(r)
    } else {
        None
    }
}

impl Editor {
    pub(in crate::surface) fn begin_text(&mut self, a: Area, p: Pt, another: bool) {
        self.pending = None;
        self.placing = Some((local(a, p), another));
    }

    pub(in crate::surface) fn place_text(
        &mut self,
        a: Area,
        p: Pt,
        done: bool,
        caption: &mut Vec<u16>,
    ) -> bool {
        let Some((_, another)) = self.placing else {
            return false;
        };
        let origin = local(a, p);
        if !done {
            self.placing = Some((origin, another));
            return true;
        }
        self.placing = None;
        if another && !caption.is_empty() {
            if self.push(Edit::Stamp(self.text_origin, caption.clone())) {
                self.text_origin = Some(origin);
                caption.clear();
            }
        } else if origin != self.text_origin.unwrap_or(DEFAULT)
            && self.push(Edit::Move(self.text_origin))
        {
            self.text_origin = Some(origin);
        }
        true
    }

    pub(super) fn paint_labels(&self, dc: HDC, a: Area, caption: &[u16], show_caret: bool) -> bool {
        let active = &self.changes[..self.cursor];
        if !show_caret
            && caption.is_empty()
            && !active.iter().any(|op| matches!(op, Edit::Stamp(..)))
        {
            return true;
        }
        dib::select_caption_font(dc);
        unsafe {
            if SetBkMode(dc, OPAQUE as _) == 0
                || SetBkColor(dc, 0x1644cd) == CLR_INVALID
                || SetTextColor(dc, 0xffffff) == CLR_INVALID
            {
                return false;
            }
        }
        for op in active {
            if let Edit::Stamp(at, text) = op
                && write(dc, a, *at, text).is_none()
            {
                return false;
            }
        }
        let (origin, text) = match self.placing {
            Some((p, true)) => {
                if write(dc, a, self.text_origin, caption).is_none() {
                    return false;
                }
                (Some(p), &[][..])
            }
            Some((p, false)) => (Some(p), caption),
            None => (self.text_origin, caption),
        };
        let Some(r) = write(dc, a, origin, text) else {
            return false;
        };
        if show_caret {
            unsafe {
                SetDCBrushColor(dc, 0x47c8ff);
                FillRect(dc, &caret(a, r), GetStockObject(DC_BRUSH));
            }
        }
        true
    }
}

impl Canvas {
    fn active_label(&self) -> Option<RECT> {
        if !self.editing || self.pinned || self.selection.w < 8 || self.selection.h < 8 {
            return None;
        }
        unsafe {
            let saved = SaveDC(self.dc);
            if saved == 0 {
                return None;
            }
            dib::select_caption_font(self.dc);
            let r = bounds(
                self.dc,
                self.selection,
                self.editor.text_origin,
                &self.caption,
            );
            RestoreDC(self.dc, saved);
            r
        }
    }

    pub(in crate::surface) fn text_caret(&self) -> Option<RECT> {
        self.active_label().map(|r| caret(self.selection, r))
    }

    pub(in crate::surface) fn type_label(&mut self, key: usize) {
        self.editor.text(&mut self.caption, key);
        let a = self.selection;
        if !self.caption.is_empty()
            && self.editor.status.is_none()
            && self
                .active_label()
                .is_some_and(|r| r.right > a.x + a.w || r.bottom > a.y + a.h)
        {
            self.editor.status =
                Some("文字超出选区，超出部分不会保存。可用 F8 和 Shift+单击另起一行");
        }
    }
}
