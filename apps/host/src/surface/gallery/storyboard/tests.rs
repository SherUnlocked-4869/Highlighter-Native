use super::*;
use thumbnail::PngFixture;

fn png(w: u32, h: u32, color: [u8; 4]) -> Vec<u8> {
    let mut data = Vec::new();
    save::encode_frame(
        (w, h, &color.repeat((w * h) as usize)),
        true,
        true,
        &mut data,
    )
    .unwrap();
    data
}
fn extra(sample: &PngFixture, index: u32, w: u32, h: u32, data: &[u8]) -> Item {
    let name = format!("HN1-{index:020}-20261220000000-region-{w}-{h}.png");
    let path = sample.path.with_file_name(&name);
    fs::write(&path, data).unwrap();
    Item::parse(&sample.item.folder, &name, stamp(&path).unwrap()).unwrap()
}
fn cells(items: &[Item]) -> Vec<(Item, String)> {
    items.iter().cloned().map(|i| (i, String::new())).collect()
}

#[test]
fn captions_numbers_and_alpha_are_flattened_outside_cells_in_selected_order() {
    let sample = PngFixture::new(6, 2, &png(6, 2, [10, 20, 30, 255]));
    let portrait = extra(&sample, 2, 2, 7, &png(2, 7, [55, 66, 77, 255]));
    let alpha = extra(&sample, 3, 3, 3, &png(3, 3, [255, 0, 0, 128]));
    let mut input = cells(&[alpha, sample.item.clone(), portrait]);
    input[2].1 = "图 & 3".into();
    let (sheet, pixels) = Sheet::render(input.clone(), 2, true, || false).unwrap();
    let (_, plain) = Sheet::render(input.clone(), 2, false, || false).unwrap();
    let expected = [[255, 127, 127, 255], [10, 20, 30, 255], [55, 66, 77, 255]];
    for (i, p) in sheet.places.iter().enumerate() {
        assert_eq!((p.width, p.height), [(3, 3), (6, 2), (2, 7)][i]);
        let [x, y, w, _] = p.slot;
        let ink = |data: &[u8]| {
            (y..y + LABEL).any(|r| {
                data[(r * sheet.width + x) * 4..(r * sheet.width + x + w) * 4]
                    .iter()
                    .any(|&v| v != 255)
            })
        };
        assert!(ink(&pixels));
        assert_eq!(ink(&plain), i == 2);
        for row in p.y..p.y + p.height {
            let start = (row * sheet.width + p.x) * 4;
            assert_eq!(
                &pixels[start..start + p.width * 4],
                expected[i].repeat(p.width)
            );
            assert_eq!(
                &pixels[start..start + p.width * 4],
                &plain[start..start + p.width * 4]
            );
        }
    }
    assert!(pixels.iter().skip(3).step_by(4).all(|&a| a == 255));
    let mut output = Vec::new();
    let (w, h) = sheet.size();
    save::encode_frame((w, h, &pixels), false, true, &mut output).unwrap();
    let mut reader = png::Decoder::new(io::Cursor::new(output))
        .read_info()
        .unwrap();
    let mut decoded = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut decoded).unwrap();
    assert_eq!(
        (info.width, info.height, info.color_type),
        (w, h, png::ColorType::Rgba)
    );
    for (bgr, &rgba) in pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(decoded.as_chunks::<4>().0)
    {
        assert_eq!([bgr[2], bgr[1], bgr[0], 255], rgba);
    }
    for bad in ["a\nb".to_string(), "W".repeat(41), "宽".repeat(40)] {
        input[1].1 = bad;
        let error = Sheet::render(input.clone(), 2, true, || false)
            .err()
            .unwrap();
        assert_eq!(error.index, Some(1));
    }
}

#[test]
fn grid_limits_and_rounding_do_not_re_fit_a_nearly_flat_cell() {
    let sample = PngFixture::new(4907, 3, &png(4907, 3, [0, 0, 32, 255]));
    let mut input = vec![sample.item.clone()];
    for i in 2..=10 {
        input.push(extra(&sample, i, 1, 3, &png(1, 3, [0, 32, 0, 255])));
    }
    for n in [0, 1, 10] {
        assert!(Sheet::render(cells(&input[..n]), 1, true, || false).is_err());
    }
    for cols in 1..=3 {
        let (page, _) = Sheet::render(cells(&input[..9]), cols, false, || false).unwrap();
        assert_eq!(page.places.len(), 9);
        assert_eq!(page.places[0].width, page.limits.0 as usize);
        assert!(page.width <= 2400 && page.height <= 3000);
        let mut large = input[..9].to_vec();
        for i in &mut large {
            i.width = 5120;
            i.height = 2880;
        }
        let layout = Sheet::layout(large, cols, true).unwrap();
        assert!(layout.width <= 2400 && layout.height <= 3000);
    }
    assert!(Sheet::render(cells(&input[..2]), 1, true, || true).is_err());
    assert!(
        Sheet::render(
            cells(&[sample.item.clone(), sample.item.clone()]),
            1,
            true,
            || false
        )
        .is_err()
    );
}

#[test]
fn sheet_reports_exact_cell_after_damage_or_revision_and_never_replaces_a_managed_name() {
    let data = png(3, 4, [0, 0, 32, 255]);
    let sample = PngFixture::new(3, 4, &data);
    let bad = extra(&sample, 2, 3, 4, b"broken");
    let invalid = Sheet::render(cells(&[sample.item.clone(), bad]), 1, false, || false)
        .err()
        .unwrap();
    assert_eq!(invalid.index, Some(1));
    let other = extra(&sample, 3, 3, 4, &data);
    let (page, pixels) = Sheet::render(
        cells(&[sample.item.clone(), other.clone()]),
        1,
        false,
        || false,
    )
    .unwrap();
    assert!(page.write(sample.path.clone(), &pixels).is_err());
    let target = sample.path.with_file_name("sheet.png");
    let newer = sample
        .path
        .with_file_name(format!("{}-v00000002.png", other.id()));
    fs::write(&newer, &data).unwrap();
    assert_eq!(
        page.write(target.clone(), &pixels).unwrap_err().index,
        Some(1)
    );
    assert!(!target.exists());
    fs::remove_file(newer).unwrap();
    fs::remove_file(&sample.path).unwrap();
    assert_eq!(
        page.write(target.clone(), &pixels).unwrap_err().index,
        Some(0)
    );
    fs::write(&sample.path, &data).unwrap();
    assert_eq!(
        page.write(target.clone(), &pixels).unwrap_err().index,
        Some(0)
    );
    assert!(!target.exists());
}
