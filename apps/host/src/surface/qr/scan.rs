//! One decode worker. Keep at most a 2400px grayscale base and a small
//! orientation map between the first pass and an explicit enhanced pass.
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[cfg(test)]
mod tests;

const LIMIT: usize = 9;
type Bounds = [u32; 4];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QrCode {
    pub text: String,
    pub link: Option<String>,
    /// Axis-aligned bounds in the original top-down, cropped screenshot.
    pub bounds: Bounds,
    pub sensitive: bool,
    pub conflict: bool,
}

fn is_private(text: &str) -> bool {
    let prefix: String = text
        // UTF-8 vCards can include one or more BOMs. Only strip them for
        // classification. A confirmed copy must preserve the original value.
        .trim_start_matches(|c: char| c == '\u{feff}' || c.is_whitespace())
        .chars()
        .take(24)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    [
        "WIFI:",
        "WIFI-DEVICE:",
        "DPP:",
        "BEGIN:VCARD",
        "MECARD:",
        "BIZCARD:",
        "BEGIN:VCALENDAR",
        "BEGIN:VEVENT",
        "OTPAUTH:",
        "OTPAUTH-MIGRATION:",
        "MATMSG:",
        "SMTP:",
        "MAILTO:",
        "SMSTO:",
        "SMS:",
        "TEL:",
    ]
    .iter()
    .any(|p| prefix.starts_with(p))
}

impl QrCode {
    fn from_text(text: String, bounds: Bounds) -> Option<Self> {
        if text.trim().is_empty()
            || text.contains('\0')
            || bounds[0] >= bounds[2]
            || bounds[1] >= bounds[3]
        {
            return None;
        }
        let link = crate::todo::ingress::web_address(text.trim())
            .and_then(|reference| url::Url::parse(&reference.target).ok())
            .map(String::from);
        let sensitive = is_private(&text);
        Some(Self {
            text,
            link,
            bounds,
            sensitive,
            conflict: false,
        })
    }
}

fn area([x, y, r, b]: Bounds) -> u64 {
    u64::from(r.saturating_sub(x)) * u64::from(b.saturating_sub(y))
}

fn same_place(a: Bounds, b: Bounds) -> bool {
    let intersection = area([
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ]);
    intersection * 5 >= area(a).max(area(b)) * 3
}

#[derive(Clone, Copy)]
struct Pass {
    w: usize,
    h: usize,
    contrast: bool,
}

#[derive(Clone)]
pub struct QrScan {
    pub width: u32,
    pub height: u32,
    pub codes: Vec<QrCode>,
    pub overflow: bool,
    gray: Option<Arc<Vec<u8>>>,
    base: (usize, usize),
    passes: Vec<Pass>,
    next: usize,
    /// BGRA overview only. The full colour source drops after the first pass.
    overview: Arc<Vec<u8>>,
    size: (usize, usize),
}

fn fit(w: usize, h: usize, scale: f64) -> (usize, usize) {
    let dim = |n: usize| ((n as f64 * scale).round() as usize).max(1);
    (dim(w), dim(h))
}

impl QrScan {
    pub fn read(width: u32, height: u32, bgra: &[u8], cancel: &AtomicBool) -> Option<Self> {
        let (w, h) = (width as usize, height as usize);
        if w.min(h) < 7
            || w.max(h) > 65535
            || w.checked_mul(h)?.checked_mul(4)? != bgra.len()
            || w * h > 33_554_432
            || cancel.load(Ordering::Acquire)
        {
            return None;
        }
        let max = w.max(h) as f64;
        let base = fit(w, h, (2400. / max).min(1.));
        let (bw, bh) = base;
        let mut gray = Vec::with_capacity(bw * bh);
        let pixel = |x: usize, y: usize| {
            let offset = ((h - 1 - y) * w + x) * 4;
            &bgra[offset..offset + 3]
        };
        for y in 0..bh {
            if cancel.load(Ordering::Acquire) {
                return None;
            }
            for x in 0..bw {
                let p = pixel(x * w / bw, y * h / bh);
                gray.push(
                    ((29 * u32::from(p[0]) + 150 * u32::from(p[1]) + 77 * u32::from(p[2]) + 128)
                        >> 8) as u8,
                );
            }
        }
        let (ow, oh) = fit(w, h, (320. / w as f64).min(210. / h as f64).min(1.));
        let mut overview = Vec::with_capacity(ow * oh * 4);
        for y in 0..oh {
            for x in 0..ow {
                overview.extend_from_slice(pixel(x * w / ow, y * h / oh));
                overview.push(255);
            }
        }
        let enlarged = (900. / w.min(h) as f64).min(3.).min(2400. / max);
        let mut passes = Vec::with_capacity(4);
        for (sw, sh) in [Some(base), (enlarged > 1.15).then(|| fit(w, h, enlarged))]
            .into_iter()
            .flatten()
        {
            if sw.min(sh) >= 20 {
                for contrast in [false, true] {
                    passes.push(Pass {
                        w: sw,
                        h: sh,
                        contrast,
                    });
                }
            }
        }
        let mut scan = Self {
            width,
            height,
            codes: Vec::new(),
            overflow: false,
            gray: Some(Arc::new(gray)),
            base,
            passes,
            next: 0,
            overview: Arc::new(overview),
            size: (ow, oh),
        };
        scan.run(cancel, true).then_some(scan)
    }

    pub fn can_continue(&self) -> bool {
        self.gray.is_some() && !self.overflow && self.next < self.passes.len()
    }

    /// Append candidates without renumbering the first results.
    pub fn more(mut self, cancel: &AtomicBool) -> Option<Self> {
        self.run(cancel, false).then_some(self)
    }

    fn add(&mut self, code: QrCode) {
        // Scrub the preview itself, not only the text label or the active
        // tile. Other positions on the same poster must be safe to inspect.
        if code.sensitive {
            self.mask_position(code.bounds);
        }
        if let Some(old) = self
            .codes
            .iter_mut()
            .find(|c| same_place(c.bounds, code.bounds))
        {
            if old.text != code.text {
                old.conflict = true;
                old.sensitive |= code.sensitive;
                old.link = None;
                old.text.clear();
                let bounds = old.bounds;
                // The two detections may be offset. Cover both rectangles.
                self.mask_position(bounds);
                if !code.sensitive && code.bounds != bounds {
                    self.mask_position(code.bounds);
                }
            }
        } else if self.codes.len() < LIMIT {
            self.codes.push(code);
        } else {
            self.overflow = true;
        }
    }

    fn run(&mut self, cancel: &AtomicBool, first: bool) -> bool {
        let Some(gray) = self.gray.clone() else {
            return !cancel.load(Ordering::Acquire);
        };
        let (bw, bh) = self.base;
        let from = self.codes.len();
        while self.can_continue() {
            let Pass { w, h, contrast } = self.passes[self.next];
            self.next += 1;
            for invert in [false, true] {
                if cancel.load(Ordering::Acquire) {
                    return false;
                }
                let mut prepared = rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| {
                    let shade = gray[(y * bh / h) * bw + x * bw / w];
                    let value = if contrast {
                        ((i32::from(shade) - 128) * 165 / 100 + 128).clamp(0, 255) as u8
                    } else {
                        shade
                    };
                    if invert { 255 - value } else { value }
                });
                if cancel.load(Ordering::Acquire) {
                    return false;
                }
                for grid in prepared.detect_grids() {
                    if cancel.load(Ordering::Acquire) {
                        return false;
                    }
                    let Ok((_, text)) = grid.decode() else {
                        continue;
                    };
                    let mut bounds = [self.width, self.height, 0, 0];
                    for p in grid.bounds {
                        let x = (p.x.clamp(0, w as i32) as usize * self.width as usize / w) as u32;
                        let y = (p.y.clamp(0, h as i32) as usize * self.height as usize / h) as u32;
                        bounds = [
                            bounds[0].min(x),
                            bounds[1].min(y),
                            bounds[2].max(x),
                            bounds[3].max(y),
                        ];
                    }
                    if let Some(code) = QrCode::from_text(text, bounds) {
                        self.add(code);
                    }
                    if self.overflow {
                        break;
                    }
                }
                if self.overflow {
                    break;
                }
            }
            if first && !self.codes.is_empty() {
                break;
            }
        }
        if !self.can_continue() {
            self.gray = None;
        }
        // Sort ONLY newly discovered locations. Group close vertical centres
        // into rows before ordering left to right.
        let fresh = &mut self.codes[from..];
        fresh.sort_by_key(|c| c.bounds[1] + c.bounds[3]);
        let mut first = 0;
        while first < fresh.len() {
            let [_, _, _, bottom] = fresh[first].bounds;
            let len = fresh[first..]
                .partition_point(|c| c.bounds[1] + c.bounds[3] <= 2 * bottom)
                .max(1);
            fresh[first..first + len].sort_by_key(|c| c.bounds[0]);
            first += len;
        }
        !cancel.load(Ordering::Acquire)
    }

    /// Inclusive overview coordinates, with room for the position outline.
    fn projected(&self, [x, y, r, b]: Bounds) -> [usize; 4] {
        let (w, h) = self.size;
        let map = |n: u32, src: u32, view: usize| (n as usize * view / src as usize).min(view - 1);
        let x0 = map(x, self.width, w).saturating_sub(2);
        let y0 = map(y, self.height, h).saturating_sub(2);
        let x1 = (map(r, self.width, w) + 2).min(w - 1);
        let y1 = (map(b, self.height, h) + 2).min(h - 1);
        [x0, y0, x1, y1]
    }

    fn mask_position(&mut self, bounds: Bounds) {
        let [x0, y0, x1, y1] = self.projected(bounds);
        let (w, _) = self.size;
        // Replacing the overview cannot affect the grayscale decode buffer,
        // and an enhanced pass cannot mutate an earlier result in the UI.
        let data = Arc::make_mut(&mut self.overview);
        for y in y0..=y1 {
            let row = &mut data[4 * (w * y + x0)..4 * (w * y + x1 + 1)];
            row.as_chunks_mut::<4>().0.fill([160, 148, 135, 255]);
        }
    }

    /// Mark the chosen position on the whole crop. The caller never needs
    /// the original pixel buffer in the result view.
    pub fn location(&self, index: usize) -> Option<(u32, u32, Vec<u8>)> {
        let t = platform_win::appearance::ToolbarTheme::default().tones;
        self.location_with_outline(index, t.primary, t.on_primary)
    }

    /// Only the two-pixel outline is chrome. Keep the opaque privacy masks
    /// from the overview intact and leave the decoder buffer untouched.
    pub fn location_with_outline(
        &self,
        index: usize,
        fill: u32,
        edge: u32,
    ) -> Option<(u32, u32, Vec<u8>)> {
        let bgra = |rgb: u32| [rgb as u8, (rgb >> 8) as u8, (rgb >> 16) as u8, 255];
        let (fill, edge) = (bgra(fill), bgra(edge));
        let [x0, y0, x1, y1] = self.projected(self.codes.get(index)?.bounds);
        let (w, h) = self.size;
        let mut pixels = (*self.overview).clone();
        for (i, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (u, v) = (i % w, i / w);
            if !(x0..=x1).contains(&u) || !(y0..=y1).contains(&v) {
                for channel in &mut pixel[..3] {
                    *channel = (*channel / 2) + 56;
                }
            } else {
                match (u - x0).min(x1 - u).min(v - y0).min(y1 - v) {
                    0 => *pixel = fill,
                    1 => *pixel = edge,
                    _ => {}
                }
            }
        }
        Some((w as u32, h as u32, pixels))
    }
}
