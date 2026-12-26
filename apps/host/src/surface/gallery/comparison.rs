//! A comparison reads the selected flattened PNG only. Never recover a base
//! layer or invoke screen capture. Keep both handles read-only until dismissal.
use super::*;
mod difference;
pub use difference::{Difference, Differences};

pub(in crate::surface) fn comparison_size(w: u32, h: u32) -> bool {
    (1..=32767).contains(&w)
        && (1..=32767).contains(&h)
        && u64::from(w) * u64::from(h) <= 16_777_216
}

pub struct ComparisonImage {
    pub item: Item,
    pub overview: (u32, u32),
    pub pixels: Vec<u8>,
    _lock: fs::File,
}

impl Item {
    pub fn comparison_image(
        &self,
        index: usize,
        cancelled: impl Fn() -> bool,
    ) -> Result<ComparisonImage, &'static str> {
        const STALE: &str = "对比图片已变更或无法读取，请重新选择";
        if cancelled() {
            return Err(STALE);
        }
        let item = self.preview_at(index).ok_or(STALE)?;
        if !comparison_size(item.width, item.height) {
            return Err("对比单图上限为 1677 万像素，长边最多 32767 像素");
        }
        let lock = item.checked_png().map_err(|_| STALE)?;
        let (w, h, pixels) = item.preview_overview(1600, cancelled).ok_or(STALE)?;
        Ok(ComparisonImage {
            item,
            overview: (w, h),
            pixels,
            _lock: lock,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::thumbnail::PngFixture;
    use super::*;

    #[test]
    fn comparison_limits_match_screen_comparison() {
        assert!(comparison_size(4096, 4096));
        assert!(comparison_size(32767, 1));
        for (w, h) in [
            (0, 2),
            (2, 0),
            (32768, 1),
            (1, 32768),
            (4096, 4097),
            (u32::MAX, 1),
        ] {
            assert!(!comparison_size(w, h));
        }
    }

    #[test]
    fn each_version_uses_its_own_size_and_pixels() {
        let mut png = vec![];
        save::encode_frame((1, 1, &[12, 34, 56, 255]), false, true, &mut png).unwrap();
        let f = PngFixture::new(1, 1, &png);
        png.clear();
        save::encode_frame(
            (2, 1, &[10, 20, 30, 255, 100, 120, 140, 255]),
            false,
            true,
            &mut png,
        )
        .unwrap();
        let name = format!("{}-v00000002.png", f.item.id);
        let path = f.path.with_file_name(&name);
        fs::write(&path, png).unwrap();
        let head = Item::parse(&f.item.folder, &name, stamp(&path).unwrap()).unwrap();
        let doc = revision::group(vec![head, f.item.clone()]).pop().unwrap();
        let current = doc.comparison_image(1, || false).unwrap();
        assert_eq!(current.overview, (2, 1));
        assert_eq!(current.pixels, [10, 20, 30, 255, 100, 120, 140, 255]);
        let original = doc.comparison_image(0, || false).unwrap();
        assert_eq!(original.overview, (1, 1));
        assert_eq!(original.pixels, [12, 34, 56, 255]);
        drop(original);
        fs::remove_file(&f.path).unwrap();
        assert!(doc.comparison_image(0, || false).is_err());
    }

    #[test]
    fn selected_version_is_flattened_locked_and_never_falls_back() {
        let mut data = Vec::new();
        save::encode_frame(
            (2, 1, &[0, 0, 0, 0, 11, 22, 33, 255]),
            true,
            true,
            &mut data,
        )
        .unwrap();
        let sample = PngFixture::new(2, 1, &data);
        assert!(sample.item.comparison_image(0, || true).is_err());
        assert!(sample.item.comparison_image(1, || false).is_err());
        let image = sample.item.comparison_image(0, || false).unwrap();
        assert_eq!(image.overview, (2, 1));
        assert_eq!(image.pixels, [255, 255, 255, 255, 11, 22, 33, 255]);
        assert!(fs::write(&sample.path, &data).is_err());
        drop(image);
        fs::remove_file(&sample.path).unwrap();
        fs::write(&sample.path, &data).unwrap();
        assert!(sample.item.comparison_image(0, || false).is_err());
    }
}
