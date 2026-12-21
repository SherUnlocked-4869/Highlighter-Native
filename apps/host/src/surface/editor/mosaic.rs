//! Grid coordinates belong to the crop. A path, repaint tile or export
//! changes only which cells are visible, never their location or colour.
use super::*;

#[cfg(test)]
mod tests;

pub(super) fn block(style: Style) -> i32 {
    style
        .scaled(match style.width {
            2 => 8,
            8 => 18,
            _ => 12,
        })
        .max(8)
}

struct Grid {
    x: i32,
    y: i32,
    cols: i32,
    rows: i32,
    step: i32,
}

impl Grid {
    fn visible(dc: HDC, crop: Area, step: i32) -> Result<Option<Self>, ()> {
        let mut clip = RECT::default();
        match unsafe { GetClipBox(dc, &mut clip) } {
            0 => return Err(()),
            NULLREGION => return Ok(None),
            _ => {}
        }
        let x = crop.x + (clip.left - crop.x).max(0) / step * step;
        let y = crop.y + (clip.top - crop.y).max(0) / step * step;
        let w = clip.right.min(crop.x + crop.w) - x;
        let h = clip.bottom.min(crop.y + crop.h) - y;
        if w <= 0 || h <= 0 {
            return Ok(None);
        }
        Ok(Some(Self {
            x,
            y,
            cols: (w + step - 1) / step,
            rows: (h + step - 1) / step,
            step,
        }))
    }

    fn draw(&self, dc: HDC, colors: &[u32]) -> bool {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: self.cols,
                biHeight: -self.rows,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        // One BGRA pixel per cell. COLORONCOLOR replicates the average
        // without introducing gradients or interpolation at cell edges.
        colors.len() == (self.cols * self.rows) as usize
            && unsafe {
                SetStretchBltMode(dc, COLORONCOLOR) != 0
                    && StretchDIBits(
                        dc,
                        self.x,
                        self.y,
                        self.cols * self.step,
                        self.rows * self.step,
                        0,
                        0,
                        self.cols,
                        self.rows,
                        colors.as_ptr().cast(),
                        &info,
                        DIB_RGB_COLORS,
                        SRCCOPY,
                    ) > 0
            }
    }

    fn protect(&self, colors: &mut [u32], r: Area) {
        // Never blend a redacted pixel back into a neighbouring visible
        // fragment of the same cell, even if the mask was added later.
        let span = |start: i32, length: i32, count: i32| {
            let a = start.div_euclid(self.step).clamp(0, count);
            let b = (start + length + self.step - 1)
                .div_euclid(self.step)
                .clamp(a, count);
            a..b
        };
        let cols = span(r.x - self.x, r.w, self.cols);
        for row in span(r.y - self.y, r.h, self.rows) {
            let offset = row * self.cols;
            colors[(offset + cols.start) as usize..(offset + cols.end) as usize].fill(0xff586474);
        }
    }
}

// A decorative pixel pattern, independent of the covered image. Generate
// the same cells when a tile is repainted, a pin is created or OCR reruns.
pub(super) fn privacy(dc: HDC, r: Area) -> bool {
    match unsafe { IntersectClipRect(dc, r.x, r.y, r.x + r.w, r.y + r.h) } {
        0 => return false,
        NULLREGION => return true,
        _ => {}
    }
    let grid = match Grid::visible(dc, r, (r.h / 3).clamp(6, 14)) {
        Ok(Some(grid)) => grid,
        Ok(None) => return true,
        Err(()) => return false,
    };
    let palette = [0xff485564, 0xff667383, 0xff586474, 0xff778493, 0xff526070];
    let colors: Vec<_> = (0..grid.cols * grid.rows)
        .map(|i| {
            let x = (grid.x - r.x) / grid.step + i % grid.cols;
            let y = (grid.y - r.y) / grid.step + i / grid.cols;
            let cell = (x as u32).wrapping_mul(73856093) ^ (y as u32).wrapping_mul(19349663);
            palette[cell as usize % palette.len()]
        })
        .collect();
    grid.draw(dc, &colors)
}

pub(super) fn brush(editor: &Editor, dc: HDC, source: HDC, crop: Area, style: Style) -> bool {
    let grid = match Grid::visible(dc, crop, block(style)) {
        Ok(Some(grid)) => grid,
        Ok(None) => return true,
        Err(()) => return false,
    };
    if source.is_null() || source == dc || crop.x < 0 || crop.y < 0 {
        return false;
    }
    let mut section = DIBSECTION::default();
    let size = size_of::<DIBSECTION>() as i32;
    unsafe {
        let bitmap = GetCurrentObject(source, OBJ_BITMAP as _);
        if GdiFlush() == 0 || GetObjectW(bitmap, size, (&raw mut section).cast()) != size {
            return false;
        }
    }
    let b = section.dsBm;
    if b.bmBits.is_null()
        || b.bmBitsPixel != 32
        || b.bmWidth < crop.x + crop.w
        || b.bmHeight < crop.y + crop.h
        || b.bmWidthBytes != b.bmWidth * 4
        || i64::from(b.bmWidth) * i64::from(b.bmHeight) > 33_554_432
    {
        return false;
    }
    // All editable canvases use allocate_dib's immutable top-down BGRA
    // bitmap, including reopened pins. The destination is a separate DC.
    let pixels = unsafe {
        std::slice::from_raw_parts(
            b.bmBits.cast::<[u8; 4]>(),
            (b.bmWidth * b.bmHeight) as usize,
        )
    };
    let mut colors = vec![0; (grid.cols * grid.rows) as usize];
    for mask in (0..editor.items.len())
        .map(|i| editor.visible(i))
        .chain(editor.draft.iter())
        .filter(|s| s.tool == Tool::Mask)
    {
        grid.protect(&mut colors, mask.rect);
    }
    for (i, color) in colors.iter_mut().enumerate() {
        if *color != 0 {
            continue;
        }
        let x = grid.x + (i as i32 % grid.cols) * grid.step;
        let y = grid.y + (i as i32 / grid.cols) * grid.step;
        let w = grid.step.min(crop.x + crop.w - x);
        let h = grid.step.min(crop.y + crop.h - y);
        let count = (w * h) as u32;
        if count < 16 {
            // Tiny partial cells on the last row/column must not turn back
            // into individual legible source pixels.
            *color = 0xff586474;
            continue;
        }
        let (mut blue, mut green, mut red) = (0u32, 0u32, 0u32);
        for row in y..y + h {
            let start = (row * b.bmWidth + x) as usize;
            for &[b, g, r, _] in &pixels[start..start + w as usize] {
                blue += u32::from(b);
                green += u32::from(g);
                red += u32::from(r);
            }
        }
        let mean = |sum| (sum + count / 2) / count;
        *color = 0xff000000 | (mean(red) << 16) | (mean(green) << 8) | mean(blue);
    }
    grid.draw(dc, &colors)
}
