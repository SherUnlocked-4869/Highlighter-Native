//! Read only the ink inside the selection. Adjacent scanlines help recover
//! the edge where a stroke covers the highlight colour. Reject unknown
//! backgrounds, clipped highlights and gaps between selections.
use super::{Area, Gesture};
use platform_win::session::WincMask;
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};
use windows::{
    Globalization::Language,
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
};

// Editor background and selected background, RGB, Winc 0.3.601 built-in themes.
const COLOURS: [(u32, u32); 16] = [
    (0x1b1e24, 0x2c4468),
    (0x252930, 0x35496b),
    (0xfbfbfc, 0xc9dcfa),
    (0xf7f4ee, 0xd6e0ee),
    (0x181a1e, 0x214283),
    (0xffffff, 0xa6d2ff),
    (0x2b2b2b, 0x214283),
    (0x121514, 0x264f78),
    (0xffffff, 0xadd6ff),
    (0xffffff, 0xb6dcff),
    (0x282c34, 0x3e4451),
    (0xfafafa, 0xe5e5e6),
    (0x101114, 0x2b4a78),
    (0x14110e, 0x4a3a22),
    (0xfcfcfd, 0xc4d8f7),
    (0xfdfbf7, 0xf0ddbf),
];

#[derive(PartialEq, Eq)]
pub(in super::super) struct Sample {
    pub(in super::super) bounds: Area,
    // Only the mask used for OCR, retained for exact verification before an action.
    ink: Vec<u8>,
}

fn distance(a: u32, b: u32) -> u8 {
    let [b1, g1, r1, _] = a.to_le_bytes();
    let [b2, g2, r2, _] = b.to_le_bytes();
    r1.abs_diff(r2).max(g1.abs_diff(g2)).max(b1.abs_diff(b2))
}

pub(super) enum Highlight {
    Covered,
    Ready(Sample),
}

// With the caret at the start, Winc draws an opaque vertical stroke over
// the first glyph. Defer recognition instead of guessing the missing part.
fn covered(
    pixels: &[u32],
    width: usize,
    top: usize,
    bottom: usize,
    left: usize,
    bg: u32,
    selected: u32,
) -> bool {
    let previous = |y| pixels[y * width + left - 1];
    let stroke = previous(top + 5);
    distance(stroke, bg) > 70
        && distance(stroke, selected) > 70
        && (top..bottom.min(top + 20))
            .filter(|&y| previous(y) == stroke)
            .count()
            >= 8
}

pub(super) fn extract(
    area: Area,
    pixels: &[u32],
    gesture: Gesture,
    line_limit: usize,
) -> Option<Highlight> {
    let width = usize::try_from(area.2 - area.0).ok()?;
    let height = usize::try_from(area.3 - area.1).ok()?;
    if width < 8 || height < 8 || width.checked_mul(height)? != pixels.len() {
        return None;
    }
    let a = gesture.start;
    let b = gesture.end;
    let mut found = None;
    for (bg, selected) in COLOURS {
        if !pixels.contains(&selected) || pixels.iter().filter(|&&v| v == bg).take(64).count() < 64
        {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some((bg, selected));
    }
    let (bg, selected) = found?;
    let mut rows = Vec::new();
    for (y, row) in pixels.chunks_exact(width).enumerate() {
        let Some(left) = row.iter().position(|&p| p == selected) else {
            continue;
        };
        let right = row.iter().rposition(|&p| p == selected)? + 1;
        if left == 0 || right == width || y == 0 || y + 1 == height {
            return None; // clipped
        }
        if right - left >= 2 {
            rows.push((y, left, right));
        }
    }
    let top = rows.first()?.0;
    let bottom = rows.last()?.0 + 1;
    let left = rows.iter().map(|r| r.1).min()?;
    let right = rows.iter().map(|r| r.2).max()?;
    let (w, h) = (right - left, bottom - top);
    if w < 4
        || !(10..=300).contains(&h)
        || w * h > 240_000
        || rows.windows(2).any(|p| p[1].0 - p[0].0 > 5)
    {
        return None;
    }
    let bounds = Area(
        area.0 + left as i32,
        area.1 + top as i32,
        area.0 + right as i32,
        area.1 + bottom as i32,
    );
    // Require both actual pointer positions, including reverse drags. On a
    // single line the outer edges must also agree, except for a double-click.
    let single = h <= line_limit && a.y.abs_diff(b.y) < (h / 2) as u32;
    let pad = (h as i32 / 2).clamp(4, 18);
    let near = |p: windows::Win32::Foundation::POINT| {
        rows.iter().any(|&(y, l, r)| {
            let x = p.x - area.0;
            (p.y - area.1).abs_diff(y as i32) <= 4 && (l as i32 - pad..=r as i32 + pad).contains(&x)
        })
    };
    if !near(a)
        || !near(b)
        || a.y.min(b.y).abs_diff(bounds.1) > line_limit as u32
        || a.y.max(b.y).abs_diff(bounds.3) > line_limit as u32
        || (a.x.abs_diff(b.x) > 6
            && single
            && (a.x.min(b.x).abs_diff(bounds.0) > pad as u32
                || a.x.max(b.x).abs_diff(bounds.2) > pad as u32))
    {
        return None;
    }
    if covered(
        pixels,
        width,
        top,
        bottom,
        rows.iter().take(10).map(|r| r.1).min()?,
        bg,
        selected,
    ) {
        return Some(Highlight::Covered);
    }
    let mut ink = vec![0; w * h];
    let mut dark = 0;
    for (i, &(y, l, r)) in rows.iter().enumerate() {
        // A stroke can cover the highlight at either edge of a glyph. On
        // wrapped lines, extend only to edges supported both above and below.
        let above = &rows[i.saturating_sub(3)..=i];
        let below = &rows[i..(i + 4).min(rows.len())];
        let start = |slice: &[(usize, usize, usize)]| slice.iter().map(|s| s.1).min().unwrap_or(l);
        let end = |slice: &[(usize, usize, usize)]| slice.iter().map(|s| s.2).max().unwrap_or(r);
        let l = if single {
            left
        } else {
            start(above).max(start(below))
        };
        let r = if single {
            right
        } else {
            end(above).min(end(below))
        };
        let slice = &pixels[y * width + l..y * width + r];
        let start = slice.iter().position(|&p| p != bg)?;
        let end = slice.iter().rposition(|&p| p != bg)?;
        let mut gap = 0;
        for x in l + start..=l + end {
            let pixel = pixels[y * width + x];
            if pixel == bg {
                return None; // Never bridge separate highlights.
            }
            if pixel == selected {
                gap = 0;
                continue;
            }
            gap += 1;
            if gap > 64 {
                return None; // unrelated patches separated by unselected text
            }
            let d = distance(pixel, selected);
            ink[(y - top) * w + x - left] = d;
            dark += usize::from(d >= 88);
        }
    }
    (dark >= 6).then_some(Highlight::Ready(Sample { bounds, ink }))
}

struct Runtime;
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

impl Sample {
    pub(in super::super) fn mask(&self) -> Option<WincMask> {
        self.image(1)
    }

    fn image(&self, zoom: usize) -> Option<WincMask> {
        let w = (self.bounds.2 - self.bounds.0) as usize;
        let h = (self.bounds.3 - self.bounds.1) as usize;
        // Preserve the edges of thin strokes, suppress isolated low-contrast
        // dots that Winc paints in spaces. Keep the original mask for review.
        let mut ink = vec![255u8; w * h];
        for (i, &contrast) in self.ink.iter().enumerate() {
            if contrast == 0 {
                continue;
            }
            let (x, y) = (i % w, i / w);
            if contrast < 76
                && !(y.saturating_sub(1)..(y + 2).min(h)).any(|yy| {
                    (x.saturating_sub(1)..(x + 2).min(w)).any(|xx| self.ink[yy * w + xx] >= 76)
                })
            {
                continue;
            }
            ink[i] = 255 - (u16::from(contrast.saturating_sub(15)) * 255 / 185).min(255) as u8;
        }
        let (cols, lines) = ((w + 16) * zoom, (h + 16) * zoom);
        if zoom == 0 || cols * lines > 2_000_000 {
            return None;
        }
        let mut image = vec![255u8; cols * lines];
        for y in 0..h * zoom {
            let row = y / zoom;
            let offset = (y + 8 * zoom) * cols + 8 * zoom;
            let mix =
                |a: u8, b: u8, k: usize| ((a as usize * (zoom - k) + b as usize * k) / zoom) as u8;
            for x in 0..w * zoom {
                let col = x / zoom;
                let at = |y: usize| {
                    mix(
                        ink[y * w + col],
                        ink[y * w + (col + 1).min(w - 1)],
                        x % zoom,
                    )
                };
                image[offset + x] = mix(at(row), at((row + 1).min(h - 1)), y % zoom);
            }
        }
        Some(WincMask {
            width: cols as u32,
            height: lines as u32,
            gray: image,
        })
    }

    pub(in super::super) fn windows_text(&self) -> Option<String> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED).ok()? };
        let _runtime = Runtime;
        let max = OcrEngine::MaxImageDimension().ok()?;
        let width = (self.bounds.2 - self.bounds.0) as u32;
        let height = self.bounds.3 - self.bounds.1;
        let zoom = (max / (width + 16)).min(if height < 32 { 2 } else { 1 });
        let image = self.image(zoom as usize)?;
        if image.height > max {
            return None;
        }
        let writer = DataWriter::new().ok()?;
        writer.WriteBytes(&image.gray).ok()?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
            &writer.DetachBuffer().ok()?,
            BitmapPixelFormat::Gray8,
            image.width as i32,
            image.height as i32,
        )
        .ok()?;

        let until = Instant::now() + Duration::from_millis(700);
        let engine = OcrEngine::TryCreateFromUserProfileLanguages().ok()?;
        let primary = recognize(&engine, &bitmap, until)?;
        // The Chinese recognizer can split Latin words or confuse periods
        // with middle dots. Only try the installed English recognizer for
        // Latin results, and keep the same deadline for both requests.
        if latin(&primary)
            && Instant::now() < until
            && let Ok(lang) = engine.RecognizerLanguage()
            && lang
                .LanguageTag()
                .is_ok_and(|tag| tag.to_string().starts_with("zh"))
            && let Ok(en) = Language::CreateLanguage(&"en-US".into())
            && let Ok(english) = OcrEngine::TryCreateFromLanguage(&en)
            && let Some(text) = recognize(&english, &bitmap, until)
            && text.lines().count() == primary.lines().count()
        {
            return Some(text);
        }
        Some(primary)
    }
}

fn latin(text: &str) -> bool {
    text.chars().any(|ch| ch.is_ascii_alphabetic())
        && text.chars().all(|ch| !ch.is_alphabetic() || ch.is_ascii())
}

fn recognize(engine: &OcrEngine, bitmap: &SoftwareBitmap, until: Instant) -> Option<String> {
    let request = engine.RecognizeAsync(bitmap).ok()?;
    let (tx, rx) = mpsc::sync_channel(1);
    request
        .when(move |result| {
            let _ = tx.try_send(result);
        })
        .ok()?;
    let Ok(result) = rx.recv_timeout(until.saturating_duration_since(Instant::now())) else {
        let _ = request.Cancel();
        return None;
    };
    let result = result.ok()?;
    let lines = result.Lines().ok()?;
    let count = lines.Size().ok()?;
    if !(1..=6).contains(&count) {
        return None;
    }
    let mut out = Vec::new();
    for i in 0..count {
        let words = lines.GetAt(i).ok()?.Words().ok()?;
        let mut line = String::new();
        let mut last = 0.;
        for j in 0..words.Size().ok()? {
            let word = words.GetAt(j).ok()?;
            let rect = word.BoundingRect().ok()?;
            let text = word.Text().ok()?.to_string();
            if text.chars().any(char::is_control) {
                return None;
            }
            if !line.is_empty() && separate(&line, &text, rect.X - last, rect.Height) {
                line.push(' ');
            }
            line.push_str(&text);
            last = rect.X + rect.Width;
        }
        if line.trim().is_empty() {
            return None;
        }
        out.push(line);
    }
    let text = out.join("\n");
    (text.encode_utf16().count() <= 320).then_some(text)
}

// Windows OCR often reports each Han character as a word. Keep an actual
// visible gap, but do not insert an artificial space between neighbours.
fn separate(previous: &str, next: &str, gap: f32, height: f32) -> bool {
    let cjk = |c: char| matches!(c as u32, 0x3000..=0x30ff | 0x3400..=0x9fff | 0xf900..=0xfaff | 0xff01..=0xff60);
    let east_asian = previous.ends_with(cjk) || next.starts_with(cjk);
    gap > height * if east_asian { 0.36 } else { 0.22 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::POINT;

    const AREA: Area = Area(0, 0, 112, 76);

    fn gesture(a: (i32, i32), b: (i32, i32)) -> Gesture {
        Gesture {
            start: POINT { x: a.0, y: a.1 },
            end: POINT { x: b.0, y: b.1 },
        }
    }

    fn rectangle(image: &mut [u32], Area(l, t, r, b): Area, rgb: u32) {
        for row in image
            .chunks_exact_mut(112)
            .take(b as usize)
            .skip(t as usize)
        {
            row[l as usize..r as usize].fill(rgb);
        }
    }

    fn fixture(bg: u32, selected: u32) -> Vec<u32> {
        let mut pixels = vec![bg; 112 * 76];
        rectangle(&mut pixels, Area(18, 10, 78, 28), selected);
        let ink = if bg < 0x808080 { 0xffffff } else { 0 };
        rectangle(&mut pixels, Area(23, 14, 27, 23), ink);
        rectangle(&mut pixels, Area(46, 15, 50, 24), ink);
        pixels
    }

    fn read(pixels: &[u32], g: Gesture) -> Option<Sample> {
        match extract(AREA, pixels, g, 32)? {
            Highlight::Ready(s) => Some(s),
            Highlight::Covered => None,
        }
    }

    #[test]
    fn same_mask_for_drag_reverse_and_double_click_but_changed_ink_is_rejected() {
        for (bg, selected) in COLOURS {
            let mut pixels = fixture(bg, selected);
            let g = gesture((18, 19), (78, 19));
            let original = read(&pixels, g).unwrap();
            assert_eq!(original.bounds, Area(18, 10, 78, 28));
            for same in [gesture((78, 19), (18, 19)), gesture((48, 19), (48, 19))] {
                assert!(read(&pixels, same).as_ref() == Some(&original));
            }
            rectangle(&mut pixels, Area(3, 12, 12, 26), 0x888888);
            assert!(read(&pixels, g).as_ref() == Some(&original));
            pixels[18 * 112 + 25] = selected;
            assert!(read(&pixels, g).as_ref() != Some(&original));
        }
    }

    #[test]
    fn reject_blank_unrelated_clipped_disjoint_or_ambiguous_highlights() {
        let (bg, selected) = COLOURS[0];
        let pixels = fixture(bg, selected);
        let g = gesture((18, 19), (78, 19));
        assert!(read(&pixels, gesture((28, 19), (55, 19))).is_none());
        assert!(read(&pixels, gesture((18, 60), (78, 60))).is_none());
        assert!(read(&pixels, gesture((100, 19), (100, 19))).is_none());
        assert!(read(&pixels[..pixels.len() - 1], g).is_none());
        assert!(read(&fixture(bg, 0x123456), g).is_none());
        for (area, color) in [
            (Area(18, 10, 78, 28), selected),
            (Area(0, 10, 22, 28), selected),
            (Area(35, 10, 37, 28), bg),
            (Area(18, 55, 78, 68), selected),
        ] {
            let mut other = pixels.clone();
            rectangle(&mut other, area, color);
            assert!(read(&other, g).is_none());
        }
        let mut ambiguous = pixels;
        rectangle(&mut ambiguous, Area(0, 55, 18, 68), COLOURS[1].0);
        rectangle(&mut ambiguous, Area(21, 55, 78, 68), COLOURS[1].1);
        assert!(read(&ambiguous, g).is_none());
    }

    #[test]
    fn caret_is_deferred_and_wrapped_ends_exclude_surrounding_words() {
        let (bg, selected) = COLOURS[0];
        let mut pixels = fixture(bg, selected);
        rectangle(&mut pixels, Area(15, 12, 18, 26), 0xfafafa);
        assert!(matches!(
            extract(AREA, &pixels, gesture((78, 19), (18, 19)), 32),
            Some(Highlight::Covered)
        ));
        let mut pixels = fixture(bg, selected);
        rectangle(&mut pixels, Area(6, 28, 52, 46), selected);
        rectangle(&mut pixels, Area(11, 33, 15, 41), 0xffffff);
        let g = gesture((18, 19), (52, 37));
        let sample = read(&pixels, g).unwrap();
        assert_eq!(sample.bounds, Area(6, 10, 78, 46));
        rectangle(&mut pixels, Area(6, 12, 15, 25), 0xeeeeee);
        rectangle(&mut pixels, Area(54, 35, 72, 44), 0xeeeeee);
        assert!(read(&pixels, g).as_ref() == Some(&sample));
    }

    #[test]
    fn preserve_visible_gaps_only_and_keep_mixed_scripts() {
        assert!(!separate("文", "字", 2., 18.));
        assert!(separate("文", "字", 12., 18.));
        assert!(separate("one", "two", 6., 14.));
        assert!(!separate("123", ".", 1., 12.));
        assert!(latin("Test 123."));
        assert!(!latin("Windows 中文"));
        assert!(!latin("日本語"));
    }
}
