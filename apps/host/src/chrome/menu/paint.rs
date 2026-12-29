use super::*;

pub(super) struct Buffer {
    bitmap: MemoryBitmap,
    width: i32,
    height: i32,
}

impl Menu {
    pub(super) fn draw(&self, row: &rows::Row, item: &DRAWITEMSTRUCT) -> bool {
        let r = item.rcItem;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 || unsafe { RectVisible(item.hDC, &r) } == 0 {
            return true;
        }
        // Stage each row offscreen so that removing a selection never presents
        // an empty row between filling the background and drawing the label.
        if let Ok(mut slot) = self.buffer.try_borrow_mut() {
            if slot.as_ref().is_none_or(|b| b.width < w || b.height < h) {
                let height = h.max(px(32, self.dpi));
                let bitmap = unsafe { MemoryBitmap::compatible(item.hDC, w, height) };
                *slot = bitmap.map(|bitmap| Buffer {
                    bitmap,
                    width: w,
                    height,
                });
            }
            if let Some(buffer) = slot.as_ref() {
                let dc = buffer.bitmap.dc();
                let local = RECT {
                    left: 0,
                    top: 0,
                    right: w,
                    bottom: h,
                };
                if self.paint(dc, local, row, item.itemState)
                    && unsafe { BitBlt(item.hDC, r.left, r.top, w, h, dc, 0, 0, SRCCOPY) } != 0
                {
                    return true;
                }
            }
        }
        self.paint(item.hDC, r, row, item.itemState)
    }

    fn paint(&self, dc: HDC, r: RECT, row: &rows::Row, state: u32) -> bool {
        unsafe {
            let save = SaveDC(dc);
            if save == 0 {
                return false;
            }
            let ok = IntersectClipRect(dc, r.left, r.top, r.right, r.bottom) > 1
                && FillRect(dc, &r, self.background) != 0;
            if ok {
                self.contents(dc, r, row, state);
            }
            RestoreDC(dc, save) != 0 && ok
        }
    }

    fn contents(&self, dc: HDC, r: RECT, row: &rows::Row, state: u32) {
        let dip = |n| px(n, self.dpi);
        let theme = &self.theme;
        let t = theme.tones;
        if row.separator() {
            let y = (r.top + r.bottom) / 2;
            let rule = RECT {
                left: r.left + dip(11),
                top: y,
                right: r.right - dip(11),
                bottom: y + 1,
            };
            unsafe {
                SetDCBrushColor(dc, colorref(t.divider));
                FillRect(dc, &rule, GetStockObject(DC_BRUSH));
            }
            return;
        }
        let disabled = row.disabled || state & (ODS_DISABLED | ODS_GRAYED) != 0;
        let hot = state & ODS_SELECTED != 0 && !disabled;
        let button = theme.button(false, hot, false, false, disabled);
        let inset = dip(4);
        if hot {
            let bounds = RECT {
                left: r.left + inset,
                top: r.top + dip(1),
                right: r.right - inset,
                bottom: r.bottom - dip(1),
            };
            super::super::round(
                dc,
                bounds,
                colorref(button.fill),
                colorref(button.edge),
                dip(theme.button_radius.min(6) * 2),
            );
        }
        let text = UiText::new(dc, dip(13));
        let flags = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS;
        unsafe {
            SetBkMode(dc, TRANSPARENT as _);
        }
        let left = r.left + dip(29);
        if row.checked || state & ODS_CHECKED != 0 {
            let check = RECT {
                left: r.left + dip(6),
                right: left - dip(1),
                ..r
            };
            let ink = if hot || disabled { button.ink } else { t.link };
            text.draw(
                check,
                &[0x2713],
                ink,
                DT_SINGLELINE | DT_VCENTER | DT_CENTER,
            );
        }
        // Windows keeps the native submenu arrow at the trailing edge.
        let mut right = r.right - dip(if row.submenu { 24 } else { 13 });
        if row.hint_width > 0 {
            let start = (right - row.hint_width - dip(3)).max(left + dip(18));
            if right > start {
                let ink = if hot || disabled {
                    button.ink
                } else {
                    t.secondary
                };
                text.draw(
                    RECT {
                        left: start,
                        right,
                        ..r
                    },
                    &row.hint,
                    ink,
                    flags | DT_RIGHT,
                );
            }
            right = start - dip(10);
        }
        if right > left {
            text.draw(
                RECT { left, right, ..r },
                &row.label,
                button.ink,
                flags | DT_LEFT,
            );
        }
    }
}
