use gpui::RenderImage;
use image::{
    AnimationDecoder, DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, Limits,
    RgbaImage,
    codecs::{gif::GifDecoder, webp::WebPDecoder},
};
use std::{
    io::Cursor,
    sync::atomic::{AtomicBool, Ordering},
};

type Size = (u32, u32);
type Decoded<T> = Result<T, &'static str>;
const INVALID: &str = "image-decode-failed";
const LARGE: &str = "image-too-large";
const EDGE: u32 = 16_384;
const PIXELS: u64 = 16_777_216;
const DECODE_BYTES: u64 = 64 * 1024 * 1024;

fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(EDGE);
    limits.max_image_height = Some(EDGE);
    limits.max_alloc = Some(DECODE_BYTES);
    limits
}

fn error(err: image::ImageError) -> &'static str {
    if matches!(err, image::ImageError::Limits(_)) {
        LARGE
    } else {
        INVALID
    }
}

// Bound both a BGRA surface and the decoder's native output (e.g. 16-bit PNG).
fn check((w, h): Size, bytes: u64) -> Decoded<()> {
    if w == 0 || h == 0 {
        return Err(INVALID);
    }
    let pixels = u64::from(w) * u64::from(h);
    if w > EDGE || h > EDGE || pixels > PIXELS || bytes.max(pixels * 4) > DECODE_BYTES {
        return Err(LARGE);
    }
    Ok(())
}

fn fit((w, h): Size, (mw, mh): Size) -> Size {
    let scale = (mw as f64 / w as f64).min(mh as f64 / h as f64).min(1.);
    let scaled = |n| (n as f64 * scale).round().max(1.) as u32;
    (scaled(w), scaled(h))
}

fn bgra(mut image: RgbaImage) -> RgbaImage {
    for pixel in image.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    image
}

fn still(
    mut decoder: impl ImageDecoder,
    size: Size,
    cancelled: &AtomicBool,
) -> Decoded<RenderImage> {
    let (w, h) = decoder.dimensions();
    check((w, h), decoder.total_bytes())?;
    let orientation = decoder.orientation().map_err(error)?;
    // Apply EXIF rotation after shrinking to avoid a full-size rotated copy.
    let bounds = if orientation.to_exif() >= 5 {
        (size.1, size.0)
    } else {
        size
    };
    let target = fit((w, h), bounds);
    let mut image = DynamicImage::from_decoder(decoder).map_err(error)?;
    if cancelled.load(Ordering::Relaxed) {
        return Err(INVALID);
    }
    if target != (w, h) {
        image = image.thumbnail_exact(target.0, target.1);
    }
    image.apply_orientation(orientation);
    Ok(RenderImage::new([Frame::new(bgra(image.into_rgba8()))]))
}

fn animated<'a>(
    decoder: impl ImageDecoder + AnimationDecoder<'a>,
    size: Size,
    cancelled: &AtomicBool,
) -> Decoded<RenderImage> {
    let source = decoder.dimensions();
    check(source, decoder.total_bytes())?;
    let (w, h) = fit(source, size);
    // Bound decoded work, frame bookkeeping and retained thumbnail bytes
    // independently. Never collect the full-resolution animation.
    let frame_limit = 256
        .min(4 * PIXELS / (u64::from(source.0) * u64::from(source.1)))
        .min(PIXELS / (u64::from(w) * u64::from(h)));
    let mut output = Vec::new();
    for frame in decoder.into_frames() {
        if cancelled.load(Ordering::Relaxed) {
            return Err(INVALID);
        }
        if output.len() as u64 >= frame_limit {
            return Err(LARGE);
        }
        let frame = frame.map_err(error)?;
        if frame.buffer().dimensions() != source {
            return Err(INVALID);
        }
        let delay = frame.delay();
        let pixels = if source == (w, h) {
            frame.into_buffer()
        } else {
            image::imageops::thumbnail(frame.buffer(), w, h)
        };
        output.push(Frame::from_parts(bgra(pixels), 0, 0, delay));
    }
    if output.is_empty() {
        return Err(INVALID);
    }
    Ok(RenderImage::new(output))
}

pub(super) fn decode(
    extension: &str,
    bytes: &[u8],
    size: Size,
    cancelled: &AtomicBool,
) -> Decoded<RenderImage> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(INVALID);
    }
    let input = Cursor::new(bytes);
    let format = match extension {
        "svg" => return svg(bytes, size),
        "avif" => return avif(bytes, size),
        "gif" => {
            let mut decoder = GifDecoder::new(input).map_err(error)?;
            decoder.set_limits(limits()).map_err(error)?;
            return animated(decoder, size, cancelled);
        }
        "webp" => {
            let mut decoder = WebPDecoder::new(input).map_err(error)?;
            decoder.set_limits(limits()).map_err(error)?;
            if decoder.has_animation() {
                let _ = decoder.set_background_color(image::Rgba([0; 4]));
                return animated(decoder, size, cancelled);
            }
            return still(decoder, size, cancelled);
        }
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "bmp" => ImageFormat::Bmp,
        "ico" => ImageFormat::Ico,
        _ => return Err(INVALID),
    };
    let mut reader = ImageReader::with_format(input, format);
    reader.limits(limits());
    still(reader.into_decoder().map_err(error)?, size, cancelled)
}

// Isolated groups, clips and filters allocate intermediate surfaces. Charge
// nested groups against the parent's remaining space; siblings reuse it.
fn check_layers(
    group: &resvg::usvg::Group,
    transform: resvg::tiny_skia::Transform,
    mut free: u64,
) -> Decoded<()> {
    if group.should_isolate() {
        let bounds = group
            .abs_layer_bounding_box()
            .transform(transform)
            .ok_or(INVALID)?;
        // Allow two antialiasing pixels on each side.
        let w = (bounds.width().ceil() as u64).saturating_add(4);
        let h = (bounds.height().ceil() as u64).saturating_add(4);
        let mut layers =
            1 + 2 * u64::from(group.clip_path().is_some()) + 2 * u64::from(group.mask().is_some());
        for filter in group.filters() {
            layers += 3 + filter.primitives().len() as u64;
        }
        free = free
            .checked_sub(w.saturating_mul(h).saturating_mul(layers))
            .ok_or(LARGE)?;
    }
    for child in group.children() {
        if let resvg::usvg::Node::Group(group) = child {
            check_layers(group, transform, free)?;
        }
    }
    Ok(())
}

fn svg(bytes: &[u8], size: Size) -> Decoded<RenderImage> {
    use resvg::{
        tiny_skia,
        usvg::{self, roxmltree},
    };

    let doc = roxmltree::Document::parse_with_options(
        std::str::from_utf8(bytes).map_err(|_| INVALID)?,
        roxmltree::ParsingOptions {
            nodes_limit: 32_768,
            ..Default::default()
        },
    )
    .map_err(|_| INVALID)?;
    let mut options = usvg::Options::default();
    // No external files or independently-sized raster surfaces.
    options.image_href_resolver.resolve_data = Box::new(|_, _, _| None);
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    let mut text = false;
    for node in doc.descendants().filter(|n| n.is_element()) {
        match node.tag_name().name() {
            "text" => text = true,
            "image" | "feImage" | "pattern" => return Err(INVALID),
            _ => {}
        }
    }
    if text {
        options.fontdb_mut().load_system_fonts();
    }
    let tree = usvg::Tree::from_xmltree(&doc, &options).map_err(|_| INVALID)?;
    let original = tree.size();
    let source = (
        original.width().ceil() as u32,
        original.height().ceil() as u32,
    );
    check(source, 0)?;
    let (w, h) = fit(source, size);
    let transform =
        tiny_skia::Transform::from_scale(w as f32 / original.width(), h as f32 / original.height());
    check_layers(tree.root(), transform, PIXELS - u64::from(w) * u64::from(h))?;
    let mut pixels = tiny_skia::Pixmap::new(w, h).ok_or(INVALID)?;
    resvg::render(&tree, transform, &mut pixels.as_mut());
    for pixel in pixels.data_mut().chunks_exact_mut(4) {
        gpui::swap_rgba_pa_to_bgra(pixel);
    }
    render(w, h, pixels.take())
}

fn render(w: u32, h: u32, pixels: Vec<u8>) -> Decoded<RenderImage> {
    let pixels = RgbaImage::from_raw(w, h, pixels).ok_or(INVALID)?;
    Ok(RenderImage::new([Frame::new(pixels)]))
}

fn avif(bytes: &[u8], size: Size) -> Decoded<RenderImage> {
    use windows::Win32::{
        Graphics::Imaging::*,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
    };
    use windows::core::Interface;
    if bytes.get(4..8) != Some(b"ftyp") {
        return Err(INVALID);
    }
    let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    // The memory stream borrows the bounded input for this synchronous call.
    // Release it and every dependent COM object before uninitializing COM.
    let decoded = (|| unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(|_| INVALID)?;
        let stream = factory.CreateStream().map_err(|_| INVALID)?;
        stream.InitializeFromMemory(bytes).map_err(|_| INVALID)?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .map_err(|_| INVALID)?;
        let frame = decoder.GetFrame(0).map_err(|_| INVALID)?;
        let (mut width, mut height) = (0, 0);
        frame
            .GetSize(&mut width, &mut height)
            .map_err(|_| INVALID)?;
        check((width, height), 0)?;
        let format = frame.GetPixelFormat().map_err(|_| INVALID)?;
        let info: IWICPixelFormatInfo = factory
            .CreateComponentInfo(&format)
            .and_then(|component| component.cast())
            .map_err(|_| INVALID)?;
        let bits = info.GetBitsPerPixel().map_err(|_| INVALID)?;
        let row_bytes = (u64::from(width) * u64::from(bits)).div_ceil(8);
        check((width, height), row_bytes * u64::from(height))?;
        let (w, h) = fit((width, height), size);
        let scaler = factory.CreateBitmapScaler().map_err(|_| INVALID)?;
        scaler
            .Initialize(&frame, w, h, WICBitmapInterpolationModeFant)
            .map_err(|_| INVALID)?;
        let converter = factory.CreateFormatConverter().map_err(|_| INVALID)?;
        converter
            .Initialize(
                &scaler,
                &GUID_WICPixelFormat32bppBGRA,
                WICBitmapDitherTypeNone,
                None::<&IWICPalette>,
                0.,
                WICBitmapPaletteTypeCustom,
            )
            .map_err(|_| INVALID)?;
        let mut pixels = vec![0; (w * h * 4) as usize];
        converter
            .CopyPixels(std::ptr::null(), w * 4, &mut pixels)
            .map_err(|_| INVALID)?;
        render(w, h, pixels)
    })();
    if initialized {
        unsafe { CoUninitialize() };
    }
    decoded
}

#[cfg(test)]
mod tests;
