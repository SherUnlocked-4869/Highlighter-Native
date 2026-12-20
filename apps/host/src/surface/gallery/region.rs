//! A physical-pixel crop for the history viewer. PNG rows above the viewport
//! must still be inflated, but only the requested pixels survive the read.
use super::{Item, thumbnail::png_bgr};

impl Item {
    pub const PREVIEW_REGION_EDGE: u32 = 8192;
    pub const PREVIEW_REGION_PIXELS: u32 = 12_000_000;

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
mod tests {
    use super::super::{save, thumbnail::PngFixture};
    use std::cell::Cell;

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
