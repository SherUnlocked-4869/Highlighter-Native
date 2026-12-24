//! Review-list changes are local and atomic. The first crop replaces only
//! the automatic full page for that source, in its existing list position.
use super::*;

#[derive(Clone, Copy)]
pub(super) enum Crop {
    Local,
    KeepFull,
    Adjust(usize),
}

impl Region {
    pub(super) fn full(source: usize, rect: Rect) -> Self {
        Self {
            source,
            rect,
            automatic: true,
        }
    }
}

pub(super) fn automatic(regions: &[Region], source: usize) -> Option<usize> {
    regions
        .iter()
        .position(|r| r.source == source && r.automatic)
}

pub(super) fn crop(
    regions: &mut Vec<Region>,
    source: usize,
    full: Rect,
    rect: Rect,
    action: Crop,
) -> Result<usize, &'static str> {
    let [x, y, right, bottom] = rect;
    let width = right.saturating_sub(x);
    let height = bottom.saturating_sub(y);
    if right > full[2]
        || bottom > full[3]
        || width < 8
        || height < 8
        || width.saturating_mul(100) < full[2]
        || height.saturating_mul(100) < full[3]
    {
        return Err("选区太小，请重新框选");
    }
    if rect == full && regions.iter().any(|r| r.source == source && r.rect != full) {
        return Err("请先恢复预览选区，再选择保留整图并追加");
    }
    let auto = automatic(regions, source);
    let replace = match action {
        Crop::Adjust(i)
            if regions
                .get(i)
                .is_some_and(|r| r.source == source && !r.automatic) =>
        {
            Some(i)
        }
        Crop::Adjust(_) => return Err("选区已变化，请重新确认"),
        Crop::KeepFull if auto.is_none() => return Err("选区已变化，请重新确认"),
        Crop::KeepFull => None,
        Crop::Local => auto,
    };
    if regions
        .iter()
        .enumerate()
        .any(|(i, r)| r.source == source && r.rect == rect && (Some(i) != replace || r.automatic))
    {
        return Err("该源图已有相同选区");
    }
    let next = Region {
        source,
        rect,
        automatic: false,
    };
    if let Some(index) = replace {
        regions[index] = next;
        return Ok(index);
    }
    if regions.len() >= MAX_REGIONS {
        return Err("选区数量已达上限");
    }
    if let Some(index) = auto {
        // A full page the user explicitly kept must survive later crops.
        regions[index].automatic = false;
    }
    regions.push(next);
    Ok(regions.len() - 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    const FULL: Rect = [0, 0, 800, 600];
    const A: Rect = [100, 40, 300, 200];
    const B: Rect = [500, 80, 680, 550];

    #[test]
    fn encoded_request_cannot_contain_pixels_outside_the_confirmed_crop() {
        let mut list = vec![Region::full(0, [0, 0, 31, 28])];
        let rect = [7, 3, 23, 14];
        crop(&mut list, 0, [0, 0, 31, 28], rect, Crop::Local).unwrap();
        let mut outputs = Vec::new();
        for background in [117, 249] {
            let mut bgra = vec![background; 31 * 28 * 4];
            for y in 3..14 {
                for x in 7..23 {
                    let index = ((27 - y) * 31 + x) * 4;
                    bgra[index..index + 4].copy_from_slice(&[x as u8, y as u8, 61, 255]);
                }
            }
            let mut png = Vec::new();
            vision::write_png(
                &mut png,
                31,
                28,
                &bgra,
                list[0].rect,
                &AtomicBool::new(false),
            )
            .unwrap();
            let decoded = image::load_from_memory(&png).unwrap().to_rgb8();
            assert_eq!(decoded.dimensions(), (16, 11));
            for (x, y, pixel) in decoded.enumerate_pixels() {
                assert_eq!(pixel.0, [61, y as u8 + 3, x as u8 + 7]);
            }
            outputs.push(png);
        }
        assert_eq!(outputs[0], outputs[1]);
    }

    #[test]
    fn first_crop_replaces_its_source_only_and_preserves_order() {
        let mut list = vec![Region::full(1, FULL), Region::full(0, FULL)];
        let before = list.clone();
        assert_eq!(crop(&mut list, 1, FULL, A, Crop::Local), Ok(0));
        assert!(list != before);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].rect, A);
        assert!(list[1] == before[1]);
        assert_eq!(crop(&mut list, 1, FULL, B, Crop::Local), Ok(2));
        assert_eq!(crop(&mut list, 0, FULL, A, Crop::Local), Ok(1));
        assert!(list.iter().all(|r| r.rect != FULL));
        assert_eq!(list.iter().map(|r| r.source).collect::<Vec<_>>(), [1, 0, 1]);
    }

    #[test]
    fn keeping_whole_is_explicit_and_further_regions_do_not_remove_it() {
        let mut list = vec![Region::full(0, FULL)];
        assert_eq!(crop(&mut list, 0, FULL, A, Crop::KeepFull), Ok(1));
        assert_eq!(crop(&mut list, 0, FULL, B, Crop::Local), Ok(2));
        assert_eq!(list[0].rect, FULL);
        assert!(!list[0].automatic);
        let before = list.clone();
        for (rect, action) in [(B, Crop::Adjust(1)), (A, Crop::Local), (A, Crop::KeepFull)] {
            assert!(crop(&mut list, 0, FULL, rect, action).is_err());
            assert!(list == before);
        }
    }

    #[test]
    fn invalid_or_excess_crops_leave_every_source_unchanged() {
        let mut list: Vec<_> = (0..MAX_REGIONS).map(|s| Region::full(s, FULL)).collect();
        let before = list.clone();
        for rect in [[9, 9, 8, 8], [10, 10, 15, 30], [50, 20, 850, 360], FULL] {
            assert!(crop(&mut list, 0, FULL, rect, Crop::Local).is_err());
        }
        assert!(crop(&mut list, 0, FULL, A, Crop::KeepFull).is_err());
        assert!(crop(&mut list, 0, FULL, A, Crop::Adjust(1)).is_err());
        assert!(list == before);
        assert_eq!(crop(&mut list, 0, FULL, A, Crop::Local), Ok(0));
        assert_eq!(list.len(), MAX_REGIONS);
    }
}
