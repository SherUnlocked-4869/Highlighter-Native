//! Vertical A4 pagination for a single checked history revision.
use super::*;

#[derive(Clone)]
pub struct WidthPages {
    item: Item,
    clear: Vec<bool>,
    ends: Vec<u32>,
}

fn capacity(width: u32) -> u32 {
    (84189 * u64::from(width) / 59528).min(u64::from(u32::MAX)) as u32
}

fn alike(a: [u8; 3], b: [u8; 3]) -> bool {
    a.into_iter().zip(b).all(|(v, w)| v.abs_diff(w) <= 7)
}

// Estimate the prevailing row color independently of background brightness.
// Tolerate a narrow vertical rule, but not the ink in a normal line of text.
fn quiet_row(row: &[u8]) -> Option<[u8; 3]> {
    let (src, _) = row.as_chunks::<3>();
    let mut samples = [1, 3, 5, 7, 9].map(|n| src[src.len() * n / 10]);
    samples.sort_unstable();
    let color = samples[2];
    let mut remaining = (src.len() / 150).min(12);
    for &pixel in src {
        if !alike(color, pixel) {
            remaining = remaining.checked_sub(1)?;
        }
    }
    Some(color)
}

const STALE: &str = "有截图已变化、缺失或损坏，请核对页序";

impl WidthPages {
    /// Compute real cuts over a synthetic roll with no quiet rows.
    #[cfg(feature = "ui-test-fixtures")]
    pub fn synthetic(item: Item) -> Result<Self, &'static str> {
        if !Self::eligible(&item) || !Self::within_limit(&item) {
            return Err("按宽分页最多支持 50 页");
        }
        let mut result = Self {
            item,
            clear: Vec::new(),
            ends: Vec::new(),
        };
        result.reflow();
        Ok(result)
    }

    pub fn eligible(item: &Item) -> bool {
        item.width > 0 && item.height > capacity(item.width)
    }

    pub fn within_limit(item: &Item) -> bool {
        item.width != 0 && item.height.div_ceil(capacity(item.width)) <= PDF_VOLUME as u32
    }

    pub fn scan(item: Item, cancelled: impl Fn() -> bool) -> Result<Self, &'static str> {
        if !Self::eligible(&item) || !Self::within_limit(&item) {
            return Err("按宽分页最多支持 50 页");
        }
        let _lock = item.checked_head().map_err(|_| STALE)?;
        let mut clear = Vec::with_capacity(item.height as usize);
        let mut previous = None;
        item.rgb_rows(|_, row| {
            if cancelled() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let current = quiet_row(row);
            clear.push(current.zip(previous).is_some_and(|(a, b)| alike(a, b)));
            previous = current;
            Ok(())
        })
        .map_err(|_| STALE)?;
        if cancelled() || !item.head_unchanged() {
            return Err(STALE);
        }
        let mut result = Self {
            item,
            clear,
            ends: vec![],
        };
        result.reflow();
        Ok(result)
    }

    pub fn item(&self) -> &Item {
        &self.item
    }

    pub fn ends(&self) -> &[u32] {
        &self.ends
    }

    pub fn quiet(&self, line: u32) -> bool {
        self.clear.get(line as usize).copied().unwrap_or(false)
    }

    pub fn limit_cut(&self, index: usize, line: u32) -> Option<u32> {
        if index >= self.ends.len().saturating_sub(1) {
            return None;
        }
        let (start, end) = self.bounds_at(index);
        Some(line.clamp(start, end))
    }

    /// The fixed prefix never moves. Leave enough room in subsequent pages
    /// even when a user drags the current line to the top of the preview.
    fn bounds_at(&self, index: usize) -> (u32, u32) {
        let start = self.ends[..index].last().copied().unwrap_or(0);
        let cap = capacity(self.item.width);
        let remaining = (PDF_VOLUME - index - 1) as u32;
        (
            (start + 1).max(
                self.item
                    .height
                    .saturating_sub(cap.saturating_mul(remaining)),
            ),
            start.saturating_add(cap).min(self.item.height),
        )
    }

    fn reflow(&mut self) {
        while self.ends.last().copied().unwrap_or(0) < self.item.height {
            let (from, limit) = self.bounds_at(self.ends.len());
            let end = if limit == self.item.height || self.quiet(limit) {
                limit
            } else {
                let min = from.max(limit.saturating_sub((capacity(self.item.width) / 6).min(240)));
                (min..limit)
                    .rev()
                    .find(|&y| self.quiet(y))
                    .map_or(limit, |bottom| {
                        let top = (min..bottom)
                            .rev()
                            .take_while(|&y| self.quiet(y))
                            .last()
                            .unwrap_or(bottom);
                        top + (bottom - top).div_ceil(2)
                    })
            };
            self.ends.push(end);
        }
    }

    pub fn adjust(&mut self, index: usize, line: Option<u32>) {
        if index >= self.ends.len().saturating_sub(1) {
            return;
        }
        self.ends.truncate(index);
        if let Some(line) = line {
            let (start, end) = self.bounds_at(index);
            self.ends.push(line.clamp(start, end));
        }
        self.reflow();
    }

    pub fn export(&self, owner: isize) -> Result<Option<usize>, &'static str> {
        let owner = owner as HWND;
        if owner.is_null() || unsafe { GetForegroundWindow() } != owner {
            return Err("请在前台导出截图");
        }
        let Some(path) = export::file::choose_format(owner, "pdf")? else {
            return Ok(None);
        };
        let target = export::file::SelectedOutput::capture(&path)?;
        let _lock = self.item.checked_head().map_err(|_| STALE)?;
        target.publish(
            |out| {
                let n = export::pdf::paginated(&self.item, &self.ends, out)?;
                if n != self.ends.len() {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                Ok(())
            },
            || self.item.head_unchanged().then_some(()).ok_or(STALE),
        )?;
        Ok(Some(self.ends.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gallery::thumbnail::PngFixture;
    use flate2::read::ZlibDecoder;
    use std::io::Cursor;

    fn fixture(w: u32, h: u32, blank: Option<std::ops::Range<u32>>) -> PngFixture {
        let mut data = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut data, w, h);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_filter(png::Filter::NoFilter);
            let mut writer = encoder.write_header().unwrap();
            let mut stream = writer.stream_writer().unwrap();
            let mut row = vec![0; w as usize * 3];
            for y in 0..h {
                if blank.as_ref().is_some_and(|b| b.contains(&y)) {
                    row.fill(18);
                } else {
                    for (x, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                        *pixel = [y as u8, (y >> 8) as u8, (x % 251) as u8];
                    }
                }
                stream.write_all(&row).unwrap();
            }
            stream.finish().unwrap();
        }
        PngFixture::new(w, h, &data)
    }

    #[test]
    fn reflows_after_drag_keeps_fixed_prefix_and_clamps_to_fifty_pages() {
        let sample = PngFixture::new(1080, 14040, &[]);
        let mut p = WidthPages {
            item: sample.item.clone(),
            ends: vec![],
            clear: vec![false; 14040],
        };
        assert_eq!(capacity(1080), 1527);
        p.reflow();
        assert_eq!(p.ends().len(), 10);
        p.adjust(0, Some(800));
        p.adjust(1, Some(0));
        assert_eq!(&p.ends()[..2], &[800, 801]);
        p.adjust(1, None);
        assert_eq!(&p.ends()[..2], &[800, 2327]);
        for i in 0..49 {
            p.adjust(i, Some(0));
            assert!(p.ends().len() <= 50);
            assert_eq!(p.ends().last(), Some(&14040));
            assert!(
                p.ends()
                    .windows(2)
                    .all(|a| a[0] < a[1] && a[1] - a[0] <= 1527)
            );
        }
        p.item.width = 10;
        p.item.height = capacity(10) * 50;
        assert!(WidthPages::within_limit(&p.item));
        p.item.height += 1;
        assert!(!WidthPages::within_limit(&p.item));
        assert!(WidthPages::scan(p.item, || false).is_err());
    }

    #[test]
    fn returning_to_whole_page_cannot_export_an_obsolete_but_readable_head() {
        let sample = fixture(12, 40, None);
        let plan = WidthPages::scan(sample.item.clone(), || false).unwrap();
        assert!(plan.ends().len() > 1);
        let path = sample.path.with_file_name("整图.pdf");
        assert_eq!(sample.item.write_whole_pdf(&path).unwrap(), 1);
        let original = fs::read(&path).unwrap();
        find(&original, "/Count 1 /Kids [");

        let newer = sample
            .path
            .with_file_name(format!("{}-v00000002.png", sample.item.id()));
        fs::copy(&sample.path, newer).unwrap();
        assert!(sample.item.checked_png().is_ok());
        assert!(plan.item().checked_head().is_err());
        let changed = sample.item.write_whole_pdf(&path).unwrap_err();
        assert_eq!((changed.invalid, changed.written), (Some(0), 0));
        assert_eq!(fs::read(&path).unwrap(), original);

        // A multi-selection trimmed down to one is still a frozen batch.
        let pending = sample.path.with_file_name("批量剩余.pdf");
        assert_eq!(
            pdf_batch::write(&pending, std::slice::from_ref(&sample.item)).unwrap(),
            1
        );
        assert!(fs::read(pending).unwrap().ends_with(b"%%EOF\n"));
    }

    #[test]
    fn dark_gutter_moves_the_cut_without_running_ocr() {
        let sample = fixture(120, 380, Some(150..162));
        let p = WidthPages::scan(sample.item.clone(), || false).unwrap();
        assert_eq!(p.ends()[0], 156);
        assert!(p.quiet(156));
        assert!(!p.quiet(169));
        assert!(WidthPages::scan(sample.item.clone(), || true).is_err());
        let other = sample
            .path
            .with_file_name(format!("{}-v00000002.png", sample.item.id()));
        fs::copy(&sample.path, other).unwrap();
        assert!(sample.item.checked_head().is_err());
        assert!(WidthPages::scan(sample.item.clone(), || false).is_err());
    }

    #[test]
    fn emit_ten_and_fifty_complete_portrait_pages_and_refuse_the_fifty_first() {
        let width = 54;
        let rows = capacity(width);
        for n in [10, 50, 51] {
            let sample = fixture(width, rows * n, None);
            let plan = WidthPages::scan(sample.item.clone(), || false);
            if n == 51 {
                assert!(plan.is_err());
                continue;
            }
            let plan = plan.unwrap();
            assert_eq!(plan.ends(), (1..=n).map(|i| i * rows).collect::<Vec<_>>());
            let mut out = Cursor::new(Vec::new());
            assert_eq!(
                export::pdf::paginated(plan.item(), plan.ends(), &mut out).unwrap(),
                n as usize
            );
            let bytes = out.into_inner();
            find(&bytes, &format!("/Count {n} /Kids ["));
            let image = b"/Subtype /Image";
            assert_eq!(
                bytes.windows(image.len()).filter(|&s| s == image).count(),
                n as usize
            );
        }
    }

    fn find(bytes: &[u8], what: &str) -> usize {
        bytes
            .windows(what.len())
            .position(|b| b == what.as_bytes())
            .unwrap()
    }

    #[test]
    fn white_background_and_transparent_pixels_survive_paging() {
        let mut png = Vec::new();
        save::encode_frame(
            (2, 5, &[30, 20, 10, 0, 255, 0, 0, 128].repeat(5)),
            true,
            true,
            &mut png,
        )
        .unwrap();
        let sample = PngFixture::new(2, 5, &png);
        let plan = WidthPages::scan(sample.item.clone(), || false).unwrap();
        assert_eq!(plan.ends(), &[2, 4, 5]);
        let mut out = Cursor::new(vec![]);
        assert_eq!(
            export::pdf::paginated(&sample.item, plan.ends(), &mut out).unwrap(),
            3
        );
        let mut source = out.get_ref().as_slice();
        for n in [2, 2, 1] {
            let im = find(source, "/Subtype /Image");
            let stream = im + find(&source[im..], "stream\n") + 7;
            let mut decoder = ZlibDecoder::new(&source[stream..]);
            let mut pixels = vec![];
            decoder.read_to_end(&mut pixels).unwrap();
            assert_eq!(pixels, [255, 255, 255, 127, 127, 255].repeat(n));
            source = &source[stream + decoder.total_in() as usize..];
        }
        assert!(quiet_row(&[255; 128 * 3]).is_some());
    }

    #[test]
    fn portrait_all_pages_use_exact_width_and_lossless_rows_even_after_short_first_cut() {
        for (w, h, ends) in [
            (1080, 3680, [800, 2240, 3680]),
            (540, 1800, [744, 1488, 1800]),
        ] {
            let sample = fixture(w, h, None);
            let mut out = Cursor::new(Vec::new());
            assert_eq!(
                export::pdf::paginated(&sample.item, &ends, &mut out).unwrap(),
                3
            );
            let bytes = out.into_inner();
            find(&bytes, "/Count 3 /Kids [3 0 R 7 0 R 11 0 R ");
            let mut source = &bytes[..];
            let mut start = 0;
            for end in ends {
                let boxpos = find(source, "/MediaBox [0 0 595.28 841.89]");
                let pos = find(source, "595.2800 0 0 ");
                let im = find(source, &format!("/Width {w} /Height {} ", end - start));
                assert!(boxpos < pos && pos < im);
                let stream = im + find(&source[im..], "stream\n") + 7;
                let mut data = vec![];
                let mut decoder = ZlibDecoder::new(&source[stream..]);
                decoder.read_to_end(&mut data).unwrap();
                assert_eq!(data.len(), ((end - start) * w * 3) as usize);
                for (index, &pixel) in data.as_chunks::<3>().0.iter().enumerate() {
                    let y = start + index as u32 / w;
                    let x = index as u32 % w;
                    assert_eq!(pixel, [y as u8, (y >> 8) as u8, (x % 251) as u8]);
                }
                source = &source[stream + decoder.total_in() as usize..];
                start = end;
            }
            assert_eq!(start, h);
            for cuts in [vec![h], vec![50, 50, h], vec![7]] {
                assert!(export::pdf::paginated(&sample.item, &cuts, Cursor::new(vec![])).is_err());
            }
        }
    }
}
