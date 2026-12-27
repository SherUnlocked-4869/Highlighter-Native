use super::*;
use gpui::{point, size};

const RED: [u8; 4] = [47, 47, 211, 255];
const GREEN: [u8; 4] = [50, 125, 46, 255];

fn output(src: &[[u8; 4]], w: u32, key: Option<[u8; 4]>, nearby: bool) -> Vec<[u8; 4]> {
    let color = key.map(|[b, g, r, _]| Color([b, g, r]));
    let data = filter::render(
        src.as_flattened(),
        (w, src.len() as u32 / w),
        color,
        nearby,
        || false,
    )
    .unwrap();
    data.as_raw().as_chunks::<4>().0.to_vec()
}

#[test]
fn exact_includes_text_and_legend_while_nearby_includes_tinted_edges_only() {
    let edge = [148, 148, 233, 255];
    let mut source = vec![[255; 4]; 13 * 11];
    for row in 0..11 {
        source[row * 13 + 7] = RED;
    }
    source[0] = RED;
    source[1] = edge;
    source[12] = RED;
    source[4 * 13 + 7] = GREEN;
    source[9 * 13 + 12] = GREEN;
    let original = source.clone();
    let exact = output(&source, 13, Some(RED), false);
    let near = output(&source, 13, Some(RED), true);
    let green = output(&source, 13, Some(GREEN), true);
    for (i, &src) in source.iter().enumerate() {
        assert_eq!(exact[i] == RED, src == RED);
        assert_eq!(near[i] == RED, src == RED);
        assert_eq!(green[i] == GREEN, src == GREEN);
        assert_eq!(green[i][3], 255);
    }
    assert_ne!(exact[1], edge);
    assert_eq!(near[1], edge);
    assert_eq!(near[4 * 13 + 7], [20, 20, 20, 255]);
    assert_eq!(near[4 * 13 + 8], [255; 4]);
    assert_eq!(source, original);
    assert_eq!(
        sample(source.as_flattened(), (13, 11), (7, 4))
            .unwrap()
            .color
            .label(),
        "#2E7D32"
    );
    assert_eq!(
        sample(source.as_flattened(), (13, 11), (0, 0))
            .unwrap()
            .color
            .label(),
        "#D32F2F"
    );
}

#[test]
fn distance_is_bounded_by_rows_and_does_not_consume_a_single_pixel_line() {
    for index in [0, 5, 6, 11, 12, 17, 18, 23] {
        let mut src = [[90, 100, 110, 255]; 24];
        src[index] = RED;
        let data = output(&src, 6, Some(RED), false);
        for (j, &pixel) in data.iter().enumerate() {
            let distance = (j % 6).abs_diff(index % 6) + (j / 6).abs_diff(index / 6);
            match distance {
                0 => assert_eq!(pixel, RED),
                1 => assert_eq!(pixel, [20, 20, 20, 255]),
                2 => assert_eq!(pixel, [255; 4]),
                _ => assert!(
                    pixel[0] > 144
                        && pixel[0] < 255
                        && pixel[0] == pixel[1]
                        && pixel[1] == pixel[2]
                ),
            }
        }
    }
    assert_eq!(output(&[RED; 4], 1, Some(RED), true), [RED; 4]);
}

#[test]
fn grayscale_uses_original_white_matte_and_gray_does_not_extend_to_near_white() {
    let image = image::RgbaImage::from_raw(2, 1, vec![30, 10, 20, 0, 211, 47, 47, 255]).unwrap();
    let src = opaque_bgra(image, || false).unwrap();
    assert_eq!(src.as_raw(), &[[255; 4], RED].as_flattened());
    let gray = output(&[[255; 4], RED], 2, None, false);
    assert_eq!(gray[0], [255; 4]);
    assert!(gray[1][0] > 47 && gray[1][0] < 211);
    assert_eq!(gray[1][0], gray[1][1]);
    let light = [249, 250, 251, 255];
    let selected = output(&[light, [255; 4]], 2, Some(light), true);
    assert_eq!(selected, [light, [20, 20, 20, 255]]);
    assert_eq!(
        sample(src.as_raw(), (2, 1), (1, 0)).unwrap().color.label(),
        "#D32F2F"
    );
    assert!(sample(src.as_raw(), (2, 1), (2, 0)).is_none());
    assert!(sample(&[], (1, 1), (0, 0)).is_none());
}

#[test]
fn drawn_rect_maps_first_last_and_scrolled_pixels_at_fractional_dpi() {
    for dpi in [1., 1.5] {
        for zoom in [true, false] {
            let layout = viewer::layout(
                (1600, 900),
                (1600, 900),
                size(px(900.), px(720.)),
                dpi,
                zoom,
            );
            let origin = if zoom {
                point(px(-50.), px(-80.))
            } else {
                point(px(100.), px(48.))
            };
            let area = Bounds::new(origin, layout.size);
            let dims = (1600, 900);
            assert_eq!(pixel(area, origin, dims), Some((0, 0)));
            let far = origin + point(layout.size.width, layout.size.height);
            assert_eq!(pixel(area, far, dims), None);
            assert_eq!(
                pixel(area, far - point(px(0.1), px(0.1)), dims),
                Some((1599, 899))
            );
            assert_eq!(pixel(area, origin - point(px(0.1), px(0.)), dims), None);
            assert_eq!(pixel(area, area.center(), dims), Some((800, 450)));
        }
    }
}

#[test]
fn cancelled_jobs_do_not_publish_to_a_reopened_view_and_hold_never_modifies_original() {
    let old = Arc::new(AtomicBool::new(false));
    let fresh = Arc::new(AtomicBool::new(false));
    let image = |color: [u8; 4]| tile(image::RgbaImage::from_raw(1, 1, color.to_vec()).unwrap());
    let source = image(RED);
    let mut view = View {
        worker: Some(fresh.clone()),
        filtered: Some(image(GREEN)),
        ..Default::default()
    };
    assert!(view.owns(&fresh) && !view.owns(&old));
    assert_eq!(view.visible(&source).as_bytes(0).unwrap(), GREEN);
    view.held = true;
    assert_eq!(view.visible(&source).as_bytes(0).unwrap(), RED);
    view.held = false;
    assert_eq!(view.visible(&source).as_bytes(0).unwrap(), GREEN);
    assert_eq!(source.as_bytes(0).unwrap(), RED);
    let count = Cell::new(0);
    let after = |n| {
        count.set(count.get() + 1);
        count.get() >= n
    };
    for n in [1, 5, 12, 20] {
        count.set(0);
        assert!(
            filter::render(
                &RED.repeat(100),
                (10, 10),
                Some(Color([47, 47, 211])),
                true,
                || after(n)
            )
            .is_none()
        );
    }
    assert!(filter::render(&RED.repeat(8193), (8193, 1), None, false, || false).is_none());
}
