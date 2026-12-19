use super::*;
use image::{Delay, Rgba, codecs::gif::GifEncoder};

fn preview(extension: &str, bytes: &[u8]) -> Decoded<RenderImage> {
    decode(extension, bytes, (16, 12), &AtomicBool::new(false))
}

#[test]
fn rejects_dimensions_pixel_product_and_native_output_budget() {
    assert_eq!(check((0, 20), 0), Err(INVALID));
    assert_eq!(check((1, EDGE + 1), 0), Err(LARGE));
    assert_eq!(check((u32::MAX, u32::MAX), 0), Err(LARGE));
    assert_eq!(check((4096, 4096), DECODE_BYTES), Ok(()));
    assert_eq!(check((4096, 4096), DECODE_BYTES * 2), Err(LARGE));
    assert_eq!(fit((4096, 1), (128, 128)), (128, 1));
    assert_eq!(fit((8, 4), (128, 128)), (8, 4));
    // Valid IHDR and start of IDAT from an 8192x4096 gray PNG. The header
    // alone must yield the limit error before reading any compressed pixels.
    let header = [
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 32, 0, 0, 0, 16, 0, 8,
        0, 0, 0, 0, 255, 162, 48, 215, 0, 0, 16, 0, 73, 68, 65, 84,
    ];
    assert_eq!(preview("png", &header).unwrap_err(), LARGE);
}

#[test]
fn raster_formats_fit_without_losing_bgra_order() {
    let source = RgbaImage::from_pixel(64, 32, Rgba([255, 0, 0, 255]));
    for extension in ["png", "jpeg", "jpg", "webp", "bmp", "ico", "gif"] {
        let format = ImageFormat::from_extension(extension).unwrap();
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(source.clone())
            .write_to(&mut bytes, format)
            .unwrap();
        let image = preview(extension, bytes.get_ref()).unwrap();
        let pixels = image.as_bytes(0).unwrap();
        assert_eq!(pixels.len(), 16 * 8 * 4, "{extension}");
        assert!(
            pixels[0] < 8 && pixels[2] > 245 && pixels[3] == 255,
            "{extension}"
        );
    }
}

#[test]
fn animation_keeps_delays_and_rejects_excess_frames() {
    let gif = |count| {
        let mut data = Vec::new();
        let frames = (0..count).map(|_| {
            Frame::from_parts(
                RgbaImage::new(4, 4),
                0,
                0,
                Delay::from_numer_denom_ms(50, 1),
            )
        });
        GifEncoder::new(&mut data).encode_frames(frames).unwrap();
        data
    };
    let animation = preview("gif", &gif(2)).unwrap();
    assert_eq!(animation.frame_count(), 2);
    assert_eq!(animation.delay(1), Delay::from_numer_denom_ms(50, 1));
    assert_eq!(preview("gif", &gif(257)).unwrap_err(), LARGE);
}

#[test]
fn svg_respects_intrinsic_dimensions_and_blocks_external_images() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 32">
        <rect width="64" height="32" fill="red"/></svg>"#;
    let image = preview("svg", svg).unwrap();
    assert_eq!(image.as_bytes(0).unwrap().len(), 16 * 8 * 4);
    assert_eq!(&image.as_bytes(0).unwrap()[..4], &[0, 0, 255, 255]);
    let huge = br#"<svg xmlns="http://www.w3.org/2000/svg" width="4097" height="4096"/>"#;
    assert_eq!(preview("svg", huge).unwrap_err(), LARGE);
    let nested = br#"<svg xmlns="http://www.w3.org/2000/svg"><image href="other.png"/></svg>"#;
    assert_eq!(preview("svg", nested).unwrap_err(), INVALID);
    let layer = br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="12">
        <g opacity="0.4"><rect width="8192" height="8192"/></g></svg>"#;
    assert_eq!(preview("svg", layer).unwrap_err(), LARGE);
}

#[test]
fn damaged_headers_and_cancelled_input_yield_no_image() {
    for ext in [
        "png", "jpg", "jpeg", "webp", "bmp", "ico", "gif", "svg", "avif",
    ] {
        assert!(preview(ext, b"broken").is_err(), "{ext}");
    }
    assert_eq!(preview("avif", b"\0\0\0\x20ftypavif").unwrap_err(), INVALID);
    assert!(decode("svg", b"<svg/>", (16, 12), &AtomicBool::new(true)).is_err());
}
