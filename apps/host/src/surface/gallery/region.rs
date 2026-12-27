//! A physical-pixel crop for the history viewer. PNG rows above the viewport
//! must still be inflated, but only the requested pixels survive the read.
use super::{
    Item,
    thumbnail::{ReadIssue, on_white, png_bgr},
};

// Test four alpha channels at once without any alignment requirement.
// Nearly all rows in a screenshot are opaque, even in an RGBA file.
fn opaque_row(row: &[u8]) -> bool {
    const MASK: u128 = 0xff000000_ff000000_ff000000_ff000000;
    let (groups, tail) = row.as_chunks::<16>();
    let alphas = groups.iter().fold(MASK, |a, p| a & u128::from_le_bytes(*p));
    alphas == MASK && tail.as_chunks::<4>().0.iter().all(|p| p[3] == 255)
}

// Dispatch once per row. A constant stride lets the compiler specialize
// palette/gray expansion and the RGB swap without a branch per pixel.
fn append_row<const N: usize>(out: &mut Vec<[u8; 4]>, row: &[u8]) {
    let pixels = row.as_chunks::<N>().0;
    if N == 4 && opaque_row(row) {
        out.extend(pixels.iter().map(|p| [p[2], p[1], p[0], 255]));
        return;
    }
    out.extend(pixels.iter().map(|pixel| {
        let [b, g, r] = match *pixel.as_slice() {
            [r, g, b, a] => on_white([b, g, r], a),
            [g, a] => on_white([g; 3], a),
            _ => png_bgr(pixel),
        };
        [b, g, r, 255]
    }));
}

impl Item {
    pub const PREVIEW_REGION_EDGE: u32 = 8192;
    pub const PREVIEW_REGION_PIXELS: u32 = 12_000_000;

    /// Ok(None) is reserved for formats handled by the full-image codec.
    /// Never re-decode a damaged or cancelled request through that fallback.
    pub fn preview_native(
        &self,
        cancelled: impl Fn() -> bool,
    ) -> Result<Option<Vec<u8>>, &'static str> {
        const BAD: &str = "图片解码失败";
        let check = || {
            if cancelled() {
                Err("已取消")
            } else {
                Ok(())
            }
        };
        check()?;
        let pixels = self.width.checked_mul(self.height).ok_or(BAD)?;
        if !(1..=Self::PREVIEW_REGION_PIXELS).contains(&pixels)
            || self.width.max(self.height) > Self::PREVIEW_REGION_EDGE
        {
            return Err(BAD);
        }
        let mut reader = match self.open_rows(true) {
            Ok(reader) => reader,
            Err(ReadIssue::Incompatible) => {
                check()?;
                return Ok(None);
            }
            Err(ReadIssue::Invalid) => return Err(BAD),
        };
        let mut bgra = Vec::new();
        let channels = reader.channels;
        for y in 0..self.height {
            check()?;
            let row = reader.next().ok_or(BAD)?;
            if y == 0 {
                check()?;
                bgra.try_reserve_exact(pixels as usize).map_err(|_| BAD)?;
            }
            match channels {
                1 => append_row::<1>(&mut bgra, row),
                2 => append_row::<2>(&mut bgra, row),
                3 => append_row::<3>(&mut bgra, row),
                4 => append_row::<4>(&mut bgra, row),
                _ => return Err(BAD),
            }
        }
        check()?;
        reader.finish(self, true).ok_or(BAD)?;
        check()?;
        Ok(Some(bgra.into_flattened()))
    }

    /// Read exactly this rectangle in original pixels, as opaque top-down BGRA.
    pub fn preview_region(
        &self,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        cancelled: impl Fn() -> bool,
    ) -> Option<Vec<u8>> {
        let pixels = width.checked_mul(height)?;
        if !(1..=Self::PREVIEW_REGION_PIXELS).contains(&pixels)
            || width.max(height) > Self::PREVIEW_REGION_EDGE
        {
            return None;
        }
        let bytes = pixels as usize * 4;
        let mut region = Vec::new();
        self.png_rows(
            x..x.checked_add(width)?,
            y..y.checked_add(height)?,
            cancelled,
            |row, channels| {
                // A scroll can cancel the job before the first visible row.
                if region.is_empty() {
                    region.try_reserve_exact(bytes).ok()?;
                }
                for pixel in row.chunks_exact(channels) {
                    let [b, g, r] = png_bgr(pixel);
                    region.extend([b, g, r, 255]);
                }
                Some(())
            },
        )?;
        (region.len() == bytes).then_some(region)
    }
}

#[cfg(test)]
mod compatibility;

#[cfg(test)]
mod tests {
    use super::super::{save, thumbnail::PngFixture};
    use std::cell::Cell;

    #[test]
    fn native_preview_checks_every_row_and_preserves_white_matte() {
        let mut png = Vec::new();
        let pixels = [7, 11, 39, 255, 23, 84, 51, 0, 255, 0, 0, 128].repeat(100);
        save::encode_frame((3, 100, &pixels), true, true, &mut png).unwrap();
        let sample = PngFixture::new(3, 100, &png);
        let item = &sample.item;
        let full = item.preview_native(|| false).unwrap().unwrap();
        assert_eq!(
            full,
            [7, 11, 39, 255, 255, 255, 255, 255, 255, 127, 127, 255].repeat(100)
        );
        assert_eq!(item.preview_region(0, 0, 3, 100, || false).unwrap(), full);
        for at in [1, 13, 93, 104] {
            let calls = Cell::new(0);
            assert_eq!(
                item.preview_native(|| {
                    calls.set(calls.get() + 1);
                    calls.get() == at
                }),
                Err("已取消")
            );
            assert_eq!(calls.get(), at);
        }
        std::fs::write(&sample.path, &png[..png.len() - 5]).unwrap();
        assert!(item.preview_native(|| false).is_err());
    }

    #[test]
    fn native_preview_distinguishes_special_depth_from_broken_png() {
        for depth in [png::BitDepth::Eight, png::BitDepth::Sixteen] {
            let mut png = vec![];
            {
                let mut encoder = png::Encoder::new(&mut png, 1, 1);
                encoder.set_color(png::ColorType::Grayscale);
                encoder.set_depth(depth);
                let mut writer = encoder.write_header().unwrap();
                let data = if depth == png::BitDepth::Eight {
                    &[73][..]
                } else {
                    &[73, 89][..]
                };
                writer.write_image_data(data).unwrap();
            }
            let sample = PngFixture::new(1, 1, &png);
            let native = sample.item.preview_native(|| false).unwrap();
            assert_eq!(
                native,
                (depth == png::BitDepth::Eight).then(|| vec![73, 73, 73, 255])
            );
        }
        let bad = PngFixture::new(1, 1, &[0; 64]);
        assert!(bad.item.preview_native(|| false).is_err());
    }

    #[test]
    fn adam7_falls_back_once_but_library_switch_and_truncated_rgb_are_terminal() {
        let mut png = vec![];
        {
            let mut encoder = png::Encoder::new(&mut png, 1, 1);
            encoder.set_color(png::ColorType::Rgb);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&[3, 7, 41])
                .unwrap();
        }
        let original = PngFixture::new(1, 1, &png);
        assert_eq!(
            original.item.preview_native(|| false).unwrap(),
            Some(vec![41, 7, 3, 255])
        );
        // A 1x1 image has exactly one populated Adam7 pass. Its compressed
        // rows are unchanged, only the interlace flag and IHDR checksum differ.
        let mut adam = png.clone();
        adam[28] = 1;
        let mut crc = flate2::Crc::new();
        crc.update(&adam[12..29]);
        adam[29..33].copy_from_slice(&crc.sum().to_be_bytes());
        let special = PngFixture::new(1, 1, &adam);
        let mut decoder = png::Decoder::new(std::io::Cursor::new(adam))
            .read_info()
            .unwrap();
        assert!(decoder.info().interlaced);
        let mut rgb = [0u8; 3];
        decoder.next_frame(&mut rgb).unwrap();
        assert_eq!(rgb, [3, 7, 41]);
        assert_eq!(special.item.preview_native(|| false).unwrap(), None);
        assert!(original.item.preview_native(|| false).is_err());
        let corrupt = PngFixture::new(1, 1, &png[..png.len() - 6]);
        assert!(corrupt.item.preview_native(|| false).is_err());
    }

    #[test]
    fn maximum_native_image_stops_at_ten_and_ninety_percent_of_rows() {
        use std::io::Write;
        let mut png = vec![];
        {
            let mut encoder = png::Encoder::new(&mut png, 4000, 3000);
            encoder.set_color(png::ColorType::Grayscale);
            encoder.set_filter(png::Filter::NoFilter);
            let mut writer = encoder.write_header().unwrap();
            let mut stream = writer.stream_writer().unwrap();
            for _ in 0..3000 {
                stream.write_all(&[31; 4000]).unwrap();
            }
            stream.finish().unwrap();
        }
        let sample = PngFixture::new(4000, 3000, &png);
        for rows in [300, 2700] {
            let calls = Cell::new(0);
            // Poll on entry, at each row and once before allocating.
            let stopped = sample.item.preview_native(|| {
                calls.set(calls.get() + 1);
                calls.get() == rows + 3
            });
            assert_eq!(stopped.err(), Some("已取消"));
            assert_eq!(calls.get(), rows + 3);
        }
    }

    #[test]
    fn region_matches_source_pixels_and_flattens_alpha() {
        let mut png = Vec::new();
        let mut pixels = [0u8; 4 * 3 * 4];
        pixels[24..32].copy_from_slice(&[11, 22, 33, 255, 44, 55, 66, 0]);
        pixels[40..48].copy_from_slice(&[0, 255, 0, 128, 77, 88, 99, 255]);
        save::encode_frame((4, 3, &pixels), true, true, &mut png).unwrap();
        let sample = PngFixture::new(4, 3, &png);
        assert_eq!(
            sample.item.preview_region(2, 1, 2, 2, || false).unwrap(),
            [
                11, 22, 33, 255, 255, 255, 255, 255, 127, 255, 127, 255, 77, 88, 99, 255
            ]
        );
        assert_eq!(
            sample.item.preview_region(3, 1, 1, 1, || false).unwrap(),
            [255; 4]
        );
    }

    #[test]
    fn region_rejects_invalid_bounds_and_stale_source() {
        let mut png = Vec::new();
        save::encode_frame((2, 2, &[255; 16]), false, true, &mut png).unwrap();
        let sample = PngFixture::new(2, 2, &png);
        for (x, y, w, h) in [
            (0, 0, 0, 1),
            (0, 1, 1, 2),
            (1, 0, 2, 1),
            (u32::MAX, 0, 1, 1),
            (0, u32::MAX, 1, 1),
            (0, 0, u32::MAX, 2),
        ] {
            assert!(sample.item.preview_region(x, y, w, h, || false).is_none());
        }
        assert!(sample.item.preview_region(0, 0, 1, 1, || false).is_some());
        std::fs::write(&sample.path, [0]).unwrap();
        assert!(sample.item.preview_region(0, 0, 1, 1, || false).is_none());
    }

    #[test]
    fn region_can_cancel_while_skipping_rows_of_long_capture() {
        let mut png = Vec::new();
        save::encode_frame((2, 9000, &vec![37; 2 * 9000 * 4]), false, true, &mut png).unwrap();
        let sample = PngFixture::new(2, 9000, &png);
        let polls = Cell::new(0);
        let cancelled = || {
            polls.set(polls.get() + 1);
            polls.get() >= 8
        };
        let item = &sample.item;
        assert!(item.preview_region(1, 8999, 1, 1, cancelled).is_none());
        assert!(polls.get() >= 8);
        assert!(item.preview_region(0, 0, 1, 8193, || false).is_none());
        assert_eq!(
            item.preview_region(1, 8999, 1, 1, || false).unwrap(),
            [37, 37, 37, 255]
        );
    }
}
