use super::*;
use std::cell::Cell;
use thumbnail::PngFixture;

fn rgba(w: u32, h: u32, pixels: &[u8]) -> Vec<u8> {
    let mut data = Vec::new();
    let mut png = png::Encoder::new(&mut data, w, h);
    png.set_color(png::ColorType::Rgba);
    let mut out = png.write_header().unwrap();
    out.write_image_data(pixels).unwrap();
    out.finish().unwrap();
    data
}

fn compare(
    w: u32,
    h: u32,
    a: &[u8],
    b: &[u8],
    check: impl FnOnce(&ComparisonImage, &mut ComparisonImage),
) {
    let fixture = PngFixture::new(w, h, &rgba(w, h, a));
    let name = format!("{}-v00000002.png", fixture.item.id);
    let path = fixture.path.with_file_name(&name);
    fs::write(&path, rgba(w, h, b)).unwrap();
    let second = Item::parse(&fixture.item.folder, &name, stamp(&path).unwrap()).unwrap();
    let doc = revision::group(vec![second, fixture.item.clone()])
        .pop()
        .unwrap();
    let left = doc.comparison_image(0, || false).unwrap();
    let mut right = doc.comparison_image(1, || false).unwrap();
    assert!(fs::write(&path, [0]).is_err());
    check(&left, &mut right);
}

#[test]
fn one_visible_pixel_in_a_long_png_survives_identical_overviews() {
    let w = 2;
    let h = 9000;
    let a = vec![255; w * h * 4];
    let mut b = a.clone();
    b[(w * h - 1) * 4] = 254;
    compare(w as u32, h as u32, &a, &b, |a, b| {
        assert_eq!(a.pixels, b.pixels);
        let changes = a.differences(b, || false).unwrap();
        assert_eq!(changes.total, 1);
        assert_eq!(
            changes.regions,
            [Difference {
                rect: [0, 8992, 2, 8],
                first: [1, 8999]
            }]
        );
        let polls = Cell::new(0);
        assert!(
            a.differences(b, || {
                polls.set(polls.get() + 1);
                polls.get() >= 180
            })
            .is_none()
        );
        assert_eq!(polls.get(), 180);
        assert_eq!(a.differences(b, || false).unwrap().regions, changes.regions);
    });
}

#[test]
fn white_composite_ignores_hidden_rgb_and_equivalent_transparency() {
    compare(
        2,
        1,
        &[1, 2, 3, 0, 0, 0, 0, 128],
        &[210, 140, 255, 0, 127, 127, 127, 255],
        |a, b| {
            assert_eq!(a.differences(b, || false).unwrap().total, 0);
            assert_eq!(a.differences(a, || false).unwrap().total, 0);
            b.item.width += 1;
            assert!(a.differences(b, || false).is_none());
            b.item.width -= 1;
            b.item.bytes += 1;
            assert!(a.differences(b, || false).is_none());
        },
    );
    let mut blocks = Blocks::new(2, 1).unwrap();
    blocks.scan(
        0,
        &[255, 255, 255, 10, 20, 30],
        &[1, 2, 3, 0, 10, 20, 30, 255],
        [3, 4],
    );
    assert_eq!(blocks.merge(|| false).unwrap().total, 0);
}

#[test]
fn a_truncated_png_is_not_an_equal_result_even_if_the_rows_match() {
    let mut encoded = rgba(1, 1, &[0, 1, 2, 255]);
    encoded.truncate(encoded.len() - 12);
    let fixture = PngFixture::new(1, 1, &encoded);
    let damaged = ComparisonImage {
        item: fixture.item.clone(),
        overview: (1, 1),
        pixels: vec![],
        _lock: fixture.item.checked_png().unwrap(),
    };
    assert!(damaged.differences(&damaged, || false).is_none());
}

#[test]
fn touching_blocks_merge_and_partial_edges_stay_inside_the_image() {
    let (w, h) = (35, 33);
    let a = vec![255; w * h * 4];
    let mut b = a.clone();
    for (x, y) in [(15, 15), (16, 15), (34, 32)] {
        b[(y * w + x) * 4 + 1] = 9;
    }
    compare(w as u32, h as u32, &a, &b, |a, b| {
        assert_eq!(
            a.differences(b, || false).unwrap().regions,
            [
                Difference {
                    rect: [0, 0, 32, 16],
                    first: [15, 15]
                },
                Difference {
                    rect: [32, 32, 3, 1],
                    first: [34, 32]
                },
            ]
        );
    });
    let mut blocks = Blocks::new(48, 32).unwrap();
    blocks.first[2] = 1;
    blocks.first[3] = 1;
    assert_eq!(blocks.merge(|| false).unwrap().total, 2);
}

#[test]
fn bounded_work_and_navigation_even_for_long_or_fragmented_images() {
    assert!(Blocks::new(4097, 4096).is_none());
    for (w, h) in [(32767, 512), (512, 32767), (4096, 4096)] {
        let mut blocks = Blocks::new(w, h).unwrap();
        assert!(blocks.first.len() <= MAX_BLOCKS);
        let stride = blocks.stride;
        for (i, value) in blocks.first.iter_mut().enumerate() {
            *value = ((i / stride + i % stride) % 2) as u16;
        }
        let changes = blocks.merge(|| false).unwrap();
        assert_eq!(changes.total, 32768);
        assert_eq!(changes.regions.len(), MAX_REGIONS);
    }
    let mut blocks = Blocks::new(4096, 4096).unwrap();
    blocks.first.fill(1);
    let polls = Cell::new(0);
    assert!(
        blocks
            .merge(|| {
                polls.set(polls.get() + 1);
                polls.get() > 3
            })
            .is_none()
    );
}
