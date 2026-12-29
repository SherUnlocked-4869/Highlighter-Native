use super::*;

pub(super) fn color(rgb: u32) -> u32 {
    rgb.swap_bytes() >> 8
}

pub(super) fn fill(dc: HDC, a: Area, rgb: u32) {
    unsafe {
        SetDCBrushColor(dc, color(rgb));
        FillRect(
            dc,
            &RECT {
                left: a.x,
                top: a.y,
                right: a.x + a.w,
                bottom: a.y + a.h,
            },
            GetStockObject(DC_BRUSH),
        );
    }
}

// One solid pixel is sufficient for translucent washes. The destination
// already contains the real pin image, including any earlier annotations.
struct Wash {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
}
impl Drop for Wash {
    fn drop(&mut self) {
        unsafe {
            if !self.old.is_null() {
                SelectObject(self.dc, self.old);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
        }
    }
}
impl Wash {
    fn new(target: HDC) -> Self {
        unsafe {
            let dc = CreateCompatibleDC(target);
            let bitmap = CreateCompatibleBitmap(target, 1, 1);
            let old = if bitmap.is_null() || dc.is_null() {
                null_mut()
            } else {
                SelectObject(dc, bitmap)
            };
            Self { dc, bitmap, old }
        }
    }
    fn apply(&self, target: HDC, scene: &Scene, range: Range<usize>, rgb: u32, opacity: u8) {
        if self.old.is_null() {
            return;
        }
        unsafe {
            SetPixelV(self.dc, 0, 0, color(rgb));
            let blend = BLENDFUNCTION {
                BlendOp: 0,
                BlendFlags: 0,
                SourceConstantAlpha: opacity,
                AlphaFormat: 0,
            };
            scene.fragments(range, |a, _| {
                AlphaBlend(target, a.x, a.y, a.w, a.h, self.dc, 0, 0, 1, 1, blend);
            });
        }
    }
}

fn line(dc: HDC, mut a: Area, vertical: bool, style: Style, scene: &Scene) {
    let (pos, length, scale, original) = if vertical {
        (&mut a.x, &mut a.w, scene.image.w, scene.source.w)
    } else {
        (&mut a.y, &mut a.h, scene.image.h, scene.source.h)
    };
    let width = ((i64::from(style.width) * i64::from(scale) + i64::from(original) / 2)
        / i64::from(original.max(1)))
    .max(1) as i32;
    *pos += if style.line == 1 {
        (*length - width).max(0)
    } else {
        (*length - width).max(0) / 2
    };
    *length = width;
    fill(dc, a, RED);
}

pub(super) fn draw(
    dc: HDC,
    screen: Area,
    image: Area,
    source: Area,
    result: &ResultText,
    view: &View,
    export: bool,
) {
    let marks = &view.marks;
    let state = &marks.state;
    let selected = if !export && state.enabled && view.scan.is_none() {
        state.range()
    } else {
        None
    };
    if state.runs.is_empty() && selected.is_none() {
        return;
    }
    let mut rows = marks.rows.borrow_mut();
    text::append(&mut rows, result);
    let top = if export {
        0
    } else {
        controls_bottom(view, screen)
    };
    let scene = Scene {
        screen,
        top,
        image,
        source,
        result,
        rows: &rows,
    };
    let saved = unsafe { SaveDC(dc) };
    if saved == 0 {
        return;
    }
    unsafe {
        IntersectClipRect(dc, 0, 0, screen.w, screen.h);
    }
    if selected.is_some() || state.runs.iter().any(|r| r.style.color != 0) {
        let wash = Wash::new(dc);
        for run in &state.runs {
            if run.style.color != 0 {
                wash.apply(
                    dc,
                    &scene,
                    run.range.clone(),
                    COLORS[run.style.color as usize - 1],
                    89,
                );
            }
        }
        if let Some(selection) = selected {
            wash.apply(dc, &scene, selection, 0x3286eb, 77);
        }
    }
    for run in &state.runs {
        if run.style.line != 0 {
            scene.fragments(run.range.clone(), |a, vertical| {
                line(dc, a, vertical, run.style, &scene)
            });
        }
    }
    if !export
        && state.enabled
        && view.scan.is_none()
        && state.quickbar
        && let Some(bar) = bar::Bar::new(state, &scene)
    {
        bar.paint(dc, state, &scene, &view.theme);
    }
    unsafe {
        RestoreDC(dc, saved);
    }
}
