//! One-pass area filtering for the card, its on-disk fallback and the viewer.
//! Keep only one line of sums in addition to the output and the PNG reader.
use super::{Identity, Item, cache, fs, io};
use std::ops::Range;
use std::os::windows::fs::OpenOptionsExt;
use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;

// The overview, viewport and two-image comparison must expand the same
// flattened PNG with the same bounds, channel rules and file identity.
pub(super) struct Expanded {
    reader: png::Reader<io::BufReader<fs::File>>,
    pub(super) channels: usize,
    bytes: usize,
    path: std::path::PathBuf,
}

pub(super) enum ReadIssue {
    Incompatible,
    Invalid,
}

impl Expanded {
    pub(super) fn next(&mut self) -> Option<&[u8]> {
        let row = self.reader.next_row().ok()??.data();
        (row.len() == self.bytes).then_some(row)
    }

    pub(super) fn finish(mut self, item: &Item, complete: bool) -> Option<()> {
        if complete {
            self.reader.finish().ok()?;
        }
        // The file or the active library may have changed during a long read.
        (item.original()? == self.path).then_some(())
    }
}

fn opaque(bgr: [u8; 3], alpha: u8) -> [u8; 3] {
    if alpha == 255 {
        bgr
    } else {
        on_white(bgr, alpha)
    }
}

// Composite before filtering, matching the viewer on transparent pixels.
#[inline]
pub(super) fn on_white(bgr: [u8; 3], alpha: u8) -> [u8; 3] {
    bgr.map(|v| 255 - ((255 - u16::from(v)) * u16::from(alpha) / 255) as u8)
}

#[inline]
pub(super) fn png_bgr(pixel: &[u8]) -> [u8; 3] {
    match *pixel {
        [g] => [g; 3],
        [g, a] => opaque([g; 3], a),
        [r, g, b] => [b, g, r],
        [r, g, b, a] => opaque([b, g, r], a),
        _ => unreachable!("8-bit expanded PNG pixel"),
    }
}

pub(super) fn fit(w: usize, h: usize, max_w: usize, max_h: usize) -> (usize, usize) {
    let ratio = (max_w as f64 / w as f64)
        .min(max_h as f64 / h as f64)
        .min(1.);
    let dw = ((w as f64 * ratio).round() as usize).max(1);
    let dh = ((h as f64 * ratio).round() as usize).max(1);
    let limit = Item::PREVIEW_REGION_PIXELS as usize;
    if dw * dh <= limit {
        return (dw, dh);
    }
    let ratio = (limit as f64 / (w * h) as f64).sqrt();
    ((w as f64 * ratio) as usize, (h as f64 * ratio) as usize)
}

pub(crate) struct ThumbnailBuilder {
    width: usize,
    height: usize,
    dw: usize,
    dh: usize,
    y: usize,
    edges: Vec<(usize, u64)>,
    sums: Vec<[u64; 3]>,
    pixels: Vec<u8>,
}

impl ThumbnailBuilder {
    /// The existing sidecar contains a little-endian size followed by BGRA.
    pub(crate) fn new(w: usize, h: usize) -> Self {
        let (dw, dh) = fit(w, h, 280, 160);
        let mut small = Self::with_size(w, h, dw, dh);
        small.pixels.reserve_exact(8 + 4 * dw * dh);
        small.pixels.extend((dw as u32).to_le_bytes());
        small.pixels.extend((dh as u32).to_le_bytes());
        small
    }

    fn with_size(width: usize, height: usize, dw: usize, dh: usize) -> Self {
        // In units of 1/dw, each output pixel covers exactly 'width' units.
        // Precompute the last source column and its share for each output.
        let edges = (1..=dw)
            .map(|x| {
                let end = x * width;
                let last = (end - 1) / dw;
                (last, (end - last * dw) as u64)
            })
            .collect();
        Self {
            width,
            height,
            dw,
            dh,
            y: 0,
            edges,
            sums: vec![[0; 3]; dw],
            pixels: Vec::new(),
        }
    }

    pub(crate) fn push_bgra(&mut self, row: &[u8], alpha: bool) -> Option<()> {
        if alpha {
            self.push::<4>(row, |[b, g, r, a]| opaque([b, g, r], a))
        } else {
            self.push::<4>(row, |[b, g, r, _]| [b, g, r])
        }
    }

    pub(crate) fn push_png(&mut self, row: &[u8], channels: usize) -> Option<()> {
        match channels {
            1 => self.push::<1>(row, |p| png_bgr(&p)),
            2 => self.push::<2>(row, |p| png_bgr(&p)),
            3 => self.push::<3>(row, |p| png_bgr(&p)),
            4 => self.push::<4>(row, |p| png_bgr(&p)),
            _ => None,
        }
    }

    fn push<const N: usize>(&mut self, row: &[u8], bgr: impl Fn([u8; N]) -> [u8; 3]) -> Option<()> {
        if self.y >= self.height || row.len() != self.width * N {
            return None;
        }
        // A large overview is optional. Wait for a validated first row before
        // reserving its one output buffer and allow a failed allocation.
        if self.y == 0 && self.pixels.is_empty() {
            self.pixels.try_reserve_exact(4 * self.dw * self.dh).ok()?;
        }
        let src = row.as_chunks::<N>().0;
        let remaining = self.height - self.y * self.dh % self.height;
        let dy = remaining.min(self.dh) as u64;
        self.y += 1;
        if self.width == self.dw && self.height == self.dh {
            for &p in src {
                let [b, g, r] = bgr(p);
                self.pixels.extend([b, g, r, 255]);
            }
            return Some(());
        }

        // A boundary can split a source pixel between at most two neighboring
        // cells on either axis. Carry that fraction forward without rounding.
        let area = (self.width * self.height) as u64;
        let mut carry = [0u64; 3];
        let mut start = 0;
        for (&(last, dx), acc) in self.edges.iter().zip(&mut self.sums) {
            let mut whole = [0u64; 3];
            for &p in &src[start..last] {
                let [b, g, r] = bgr(p);
                whole[0] += u64::from(b);
                whole[1] += u64::from(g);
                whole[2] += u64::from(r);
            }
            let edge = bgr(src[last]);
            start = last + 1;
            for c in 0..3 {
                let v = u64::from(edge[c]);
                let value = carry[c] + whole[c] * self.dw as u64 + v * dx;
                carry[c] = v * (self.dw as u64 - dx);
                acc[c] += value * dy;
                if remaining <= self.dh {
                    self.pixels.push(((acc[c] + area / 2) / area) as u8);
                    acc[c] = value * (self.dh as u64 - dy);
                }
            }
            if remaining <= self.dh {
                self.pixels.push(255);
            }
        }
        Some(())
    }

    pub(crate) fn finish(self) -> Option<Vec<u8>> {
        (self.y == self.height).then_some(self.pixels)
    }
}

fn card_bounds(max_width: u32, max_height: u32) -> (u32, u32) {
    (max_width.min(960), max_height.min(480))
}

impl Item {
    /// A first-paint lookup may validate PNG metadata but must never read
    /// original pixels, fall back to a legacy sidecar or create a cache file.
    pub fn cached_thumbnail(
        &self,
        max_width: u32,
        max_height: u32,
        cancelled: impl Fn() -> bool,
    ) -> Option<(u32, u32, Vec<u8>)> {
        let (mw, mh) = card_bounds(max_width, max_height);
        if mw == 0 || mh == 0 || self.width == 0 || self.height == 0 || self.damaged || cancelled()
        {
            return None;
        }
        let (w, h) = fit(
            self.width as usize,
            self.height as usize,
            mw as usize,
            mh as usize,
        );
        let (w, h) = (w as u32, h as u32);
        Some((w, h, cache::read(self, w, h, &cancelled)?))
    }

    /// Generate a known miss once the viewport settles, without a second lookup.
    pub fn generate_thumbnail(
        &self,
        max_width: u32,
        max_height: u32,
        cancelled: impl Fn() -> bool,
    ) -> Option<(u32, u32, Vec<u8>)> {
        let (mw, mh) = card_bounds(max_width, max_height);
        let mut tile = self.scaled_png(mw, mh, &cancelled)?;
        let stored = cache::store(self, tile.0, tile.1, &mut tile.2, &cancelled).is_some();
        (!cancelled() && (stored || self.original().is_some())).then_some(tile)
    }

    /// Settled cards that haven't been checked yet can take either path.
    pub fn scaled_thumbnail(
        &self,
        max_width: u32,
        max_height: u32,
        cancelled: impl Fn() -> bool,
    ) -> Option<(u32, u32, Vec<u8>)> {
        self.cached_thumbnail(max_width, max_height, &cancelled)
            .or_else(|| self.generate_thumbnail(max_width, max_height, cancelled))
    }

    pub fn preview_overview(
        &self,
        edge: u32,
        cancelled: impl Fn() -> bool,
    ) -> Option<(u32, u32, Vec<u8>)> {
        let edge = edge.min(4096);
        self.scaled_png(edge, edge, cancelled)
    }

    pub(super) fn scaled_png(
        &self,
        max_width: u32,
        max_height: u32,
        cancelled: impl Fn() -> bool,
    ) -> Option<(u32, u32, Vec<u8>)> {
        if max_width == 0 || max_height == 0 || self.width == 0 || self.height == 0 || cancelled() {
            return None;
        }
        let (w, h) = (self.width as usize, self.height as usize);
        let (dw, dh) = fit(w, h, max_width as usize, max_height as usize);
        let mut image = ThumbnailBuilder::with_size(w, h, dw, dh);
        self.png_rows(0..self.width, 0..self.height, cancelled, |row, channels| {
            image.push_png(row, channels)
        })?;
        Some((dw as u32, dh as u32, image.finish()?))
    }

    pub(super) fn png_rows(
        &self,
        columns: Range<u32>,
        rows: Range<u32>,
        cancelled: impl Fn() -> bool,
        mut consume: impl FnMut(&[u8], usize) -> Option<()>,
    ) -> Option<()> {
        if columns.is_empty()
            || columns.end > self.width
            || rows.is_empty()
            || rows.end > self.height
            || cancelled()
        {
            return None;
        }
        let mut reader = self.expanded()?;
        let channels = reader.channels;
        let bytes = columns.start as usize * channels..columns.end as usize * channels;
        for y in 0..rows.end {
            if cancelled() {
                return None;
            }
            let row = reader.next()?;
            if y >= rows.start {
                consume(&row[bytes.clone()], channels)?;
            }
        }
        if cancelled() {
            return None;
        }
        reader.finish(self, rows.end == self.height)?;
        (!cancelled()).then_some(())
    }

    pub(super) fn expanded(&self) -> Option<Expanded> {
        self.open_rows(false).ok()
    }

    pub(super) fn open_rows(&self, native: bool) -> Result<Expanded, ReadIssue> {
        use ReadIssue::{Incompatible, Invalid};
        if self.damaged
            || self.bytes > 140 * 1024 * 1024
            || self.width > 262_144
            || u64::from(self.width) * u64::from(self.height) > 33_554_432
        {
            return Err(Invalid);
        }
        let path = self.path("png").map_err(|_| Invalid)?;
        let file = fs::File::options()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)
            .map_err(|_| Invalid)?;
        if Identity::read(&file, false).map_err(|_| Invalid)? != (self.bytes, self.file) {
            return Err(Invalid);
        }
        let mut decoder = png::Decoder::new_with_limits(
            io::BufReader::new(file),
            png::Limits {
                bytes: 8 * 1024 * 1024,
            },
        );
        decoder.set_ignore_text_chunk(true);
        decoder.set_ignore_iccp_chunk(true);
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let header = decoder.read_header_info().map_err(|_| Invalid)?;
        if header.width != self.width || header.height != self.height {
            return Err(Invalid);
        }
        // Preserve the full viewer's former 16-bit conversion and Adam7 support.
        if header.interlaced || (native && header.bit_depth == png::BitDepth::Sixteen) {
            return Err(Incompatible);
        }
        let reader = decoder.read_info().map_err(|_| Invalid)?;
        let (color, depth) = reader.output_color_type();
        if reader.info().animation_control.is_some()
            || depth != png::BitDepth::Eight
            || color == png::ColorType::Indexed
        {
            return Err(Incompatible);
        }
        let channels = color.samples();
        Ok(Expanded {
            reader,
            channels,
            bytes: self.width as usize * channels,
            path,
        })
    }
}

#[cfg(test)]
pub(super) struct PngFixture {
    pub(super) item: Item,
    pub(super) path: std::path::PathBuf,
}

#[cfg(test)]
impl PngFixture {
    pub(super) fn new(width: u32, height: u32, png: &[u8]) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join(format!(
                ".tmp-gallery-preview-{}-{}-{}",
                std::process::id(),
                super::SystemTime::now()
                    .duration_since(super::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            ));
        fs::create_dir(&dir).unwrap();
        super::tests::ROOT.set(Some(dir.clone()));
        let name = format!("HN1-00000000000000000001-20261220000000-region-{width}-{height}.png");
        let path = dir.join(&name);
        fs::write(&path, png).unwrap();
        let folder = std::sync::Arc::new(super::directory(false).unwrap());
        let item = Item::parse(&folder, &name, super::stamp(&path).unwrap()).unwrap();
        Self { item, path }
    }
}

#[cfg(test)]
impl Drop for PngFixture {
    fn drop(&mut self) {
        super::tests::ROOT.set(None);
        fs::remove_dir_all(self.path.parent().unwrap()).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gallery::{save, thumbnail};
    use std::cell::Cell;

    #[test]
    fn sidecar_averages_fine_lines_without_changing_the_format() {
        let pixels = [0, 10, 40, 0, 255, 90, 60, 0].repeat(280 * 2);
        let thumb = thumbnail(560, 2, &pixels, false, true);
        assert_eq!(&thumb[..8], &[24, 1, 0, 0, 1, 0, 0, 0]);
        assert_eq!(&thumb[8..], [128, 50, 50, 255].repeat(280));
        let rows = [1, 2, 3, 255, 4, 5, 6, 0];
        assert_eq!(
            &thumbnail(1, 2, &rows, true, false)[8..],
            &[255, 255, 255, 255, 1, 2, 3, 255]
        );
        let mut partial = ThumbnailBuilder::new(2, 2);
        assert!(partial.push_png(&[1, 2, 3], 3).is_none());
        partial.push_bgra(&rows, false).unwrap();
        assert!(partial.finish().is_none());
        let mut imported = ThumbnailBuilder::new(1, 2);
        imported.push_png(&[0, 128], 2).unwrap();
        imported.push_png(&[10, 20, 30], 3).unwrap();
        assert_eq!(
            &imported.finish().unwrap()[8..],
            &[127, 127, 127, 255, 30, 20, 10, 255]
        );
    }

    #[test]
    fn fractional_footprints_cover_all_source_pixels() {
        // Brute-force overlap reference for odd, even, narrow and near-1:1 sizes.
        let overlap = |x: usize, i: usize, width: usize, dw: usize| {
            ((x + 1) * width)
                .min((i + 1) * dw)
                .saturating_sub((x * width).max(i * dw))
        };
        for (w, h) in [(1, 7), (8, 1), (9, 8), (8, 7)] {
            let input: Vec<u8> = (0..w * h).map(|i| (i * 73) as u8).collect();
            for dw in 1..=w {
                for dh in 1..=h {
                    let mut builder = ThumbnailBuilder::with_size(w, h, dw, dh);
                    for row in input.chunks_exact(w) {
                        builder.push_png(row, 1).unwrap();
                    }
                    let pixels = builder.finish().unwrap();
                    assert_eq!(pixels.len(), 4 * dw * dh);
                    for (p, bgra) in pixels.as_chunks::<4>().0.iter().enumerate() {
                        let sum = input
                            .iter()
                            .enumerate()
                            .map(|(i, &v)| {
                                overlap(p % dw, i % w, w, dw)
                                    * overlap(p / dw, i / w, h, dh)
                                    * usize::from(v)
                            })
                            .sum::<usize>();
                        let expected = ((sum + w * h / 2) / (w * h)) as u8;
                        assert_eq!(*bgra, [expected, expected, expected, 255]);
                    }
                }
            }
        }
    }

    #[test]
    fn fresh_tile_uses_original_even_with_legacy_sidecar() {
        let mut png = vec![];
        let pixels = [0, 0, 0, 255, 100, 50, 4, 255, 200, 100, 8, 255];
        save::encode_frame((3, 1, &pixels), false, true, &mut png).unwrap();
        let sample = PngFixture::new(3, 1, &png);
        let old = thumbnail(1, 1, &[77; 4], false, true);
        let path = sample.path.with_extension("thumb");
        fs::write(&path, &old).unwrap();
        assert_eq!(sample.item.thumbnail().unwrap().2, [77, 77, 77, 255]);
        assert_eq!(
            sample.item.scaled_thumbnail(2, 1, || false).unwrap(),
            (2, 1, vec![33, 17, 1, 255, 167, 83, 7, 255])
        );
        assert_eq!(
            sample.item.scaled_thumbnail(960, 480, || false).unwrap(),
            (3, 1, pixels.to_vec())
        );
        assert!(sample.item.scaled_thumbnail(0, 1, || false).is_none());
        assert_eq!(fs::read(path).unwrap(), old);
    }

    #[test]
    fn overview_fits_long_and_square_images_without_stretching() {
        assert_eq!(fit(5000, 5000, 4096, 4096), (3464, 3464));
        assert_eq!(fit(1920, 1080, 960, 480), (853, 480));
        assert_eq!(fit(3840, 2160, 280, 160), (280, 158));
        let mut png = vec![];
        let pixels = [3, 8, 9, 255].repeat(8 * 16384);
        save::encode_frame((8, 16384, &pixels), true, true, &mut png).unwrap();
        let sample = PngFixture::new(8, 16384, &png);
        let image = sample.item.preview_overview(8192, || false).unwrap();
        assert_eq!(image, (2, 4096, [3, 8, 9, 255].repeat(2 * 4096)));
        let (w, h, pixels) = sample.item.preview_overview(2048, || false).unwrap();
        assert_eq!((w, h, pixels.len()), (1, 2048, 8192));
    }

    #[test]
    fn png_stream_cancels_and_rechecks_the_library_after_decoding() {
        let mut png = vec![];
        save::encode_frame((5, 10, &[0; 200]), false, true, &mut png).unwrap();
        let sample = PngFixture::new(5, 10, &png);
        let n = Cell::new(0);
        assert!(
            sample
                .item
                .scaled_thumbnail(2, 4, || {
                    n.set(n.get() + 1);
                    n.get() >= 5
                })
                .is_none()
        );
        assert_eq!(n.get(), 5);
        let changed = sample.path.with_extension("other");
        assert!(
            sample
                .item
                .png_rows(
                    0..5,
                    0..10,
                    || false,
                    |_, _| {
                        crate::gallery::tests::ROOT.set(Some(changed.clone()));
                        Some(())
                    }
                )
                .is_none()
        );
    }
}
