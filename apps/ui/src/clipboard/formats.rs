//! In-memory clipboard formats. No filesystem access or platform handles here.
use std::{
    fmt,
    hash::{DefaultHasher, Hasher},
    sync::Arc,
};

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Content {
    Text(String),
    Image(Bitmap),
    Archived(super::history::archive::Photo),
    Saved(super::history::archive::Record),
    Files(Vec<String>),
}

impl Content {
    pub(super) fn image(&self) -> bool {
        matches!(self, Self::Image(_) | Self::Archived(_))
    }
    // May decrypt the original. Only invoke from an existing background job.
    pub(super) fn original(&self) -> Result<Bitmap, &'static str> {
        match self {
            Self::Image(bitmap) => Ok(bitmap.clone()),
            Self::Archived(photo) => photo.original(),
            _ => Err(BAD_IMAGE),
        }
    }
}

impl fmt::Debug for Content {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(_) => f.write_str("Text(..)"),
            Self::Image(image) => fmt::Debug::fmt(image, f),
            Self::Archived(_) => f.write_str("Archived(..)"),
            Self::Saved(_) => f.write_str("Saved(..)"),
            Self::Files(files) => f.debug_tuple("Files").field(&files.len()).finish(),
        }
    }
}

const INFO: usize = 40; // BITMAPINFOHEADER
const MAX_PIXELS: u32 = 9_000_000;
// GlobalSize may include unused allocation space after the packed DIB.
pub(super) const MAX_DIB_BYTES: usize = (124 + MAX_PIXELS as usize * 4).next_multiple_of(4096);
const BAD_IMAGE: &str = "图片格式不支持或数据不完整";
const LARGE_IMAGE: &str = "图片超过 900 万像素";

pub(super) fn encoded_format(bytes: &[u8]) -> Result<image::ImageFormat, &'static str> {
    use image::ImageFormat;
    let format = image::guess_format(bytes).map_err(|_| BAD_IMAGE)?;
    match format {
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Bmp => Ok(format),
        _ => Err(BAD_IMAGE),
    }
}

#[derive(Clone, Eq)]
pub(crate) struct Bitmap {
    width: u32,
    height: u32,
    fingerprint: u64,
    pub(super) digest: Option<[u8; 32]>,
    // Share a single allocation across history, preview and asynchronous copy.
    pixels: Arc<Vec<u8>>,
}

impl PartialEq for Bitmap {
    fn eq(&self, other: &Self) -> bool {
        self.width == other.width
            && self.height == other.height
            && (Arc::ptr_eq(&self.pixels, &other.pixels)
                || (self.fingerprint == other.fingerprint
                    && self.pixels.as_slice() == other.pixels.as_slice()))
    }
}

impl fmt::Debug for Bitmap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Bitmap")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

impl Bitmap {
    fn from_bgra(width: u32, height: u32, pixels: Vec<u8>) -> Self {
        use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
        let mut digest = [0; 32];
        let status = unsafe {
            BCryptHash(
                BCRYPT_SHA256_ALG_HANDLE,
                std::ptr::null(),
                0,
                pixels.as_ptr(),
                pixels.len() as u32,
                digest.as_mut_ptr(),
                32,
            )
        };
        // Both intake workers arrive here after normalizing orientation and
        // alpha. Sample at most 64 KiB, including the first and last blocks.
        // Matching samples never prove equality, even for small images.
        const BLOCK: usize = 64;
        const SAMPLES: usize = 1024;
        let mut hash = DefaultHasher::new();
        if pixels.len() <= BLOCK * SAMPLES {
            hash.write(&pixels);
        } else {
            let span = (pixels.len() - BLOCK) as u64;
            for index in 0..SAMPLES as u64 {
                let start = (index * span / (SAMPLES as u64 - 1)) as usize;
                hash.write(&pixels[start..start + BLOCK]);
            }
        }
        Self {
            width,
            height,
            fingerprint: hash.finish(),
            digest: (status >= 0).then_some(digest),
            pixels: Arc::new(pixels),
        }
    }

    pub(crate) fn width(&self) -> u32 {
        self.width
    }
    pub(crate) fn height(&self) -> u32 {
        self.height
    }
    pub(crate) fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    pub(super) fn reduced(&self, edge: u32) -> Self {
        let divisor = self.width.max(self.height);
        if divisor <= edge {
            return self.clone();
        }
        let scale = |n: u32| ((u64::from(n) * u64::from(edge) / u64::from(divisor)) as u32).max(1);
        let (w, h) = (scale(self.width), scale(self.height));
        let sample = |i: u32, target: u32, full: u32| {
            ((u64::from(i) * 2 + 1) * u64::from(full) / (u64::from(target) * 2)) as usize
        };
        let mut pixels = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let row = sample(y, h, self.height) * self.width as usize;
            for x in 0..w {
                let i = 4 * (row + sample(x, w, self.width));
                pixels.extend_from_slice(&self.pixels[i..i + 4]);
            }
        }
        Self::from_bgra(w, h, pixels)
    }

    // The session owns a headerless, tightly packed bottom-up BGRX buffer.
    // Flip and normalize each pair of rows in one pass, retaining its allocation.
    pub(super) fn from_session_pixels(
        width: u32,
        height: u32,
        mut pixels: Vec<u8>,
    ) -> Result<Self, &'static str> {
        let count = width.checked_mul(height).ok_or(LARGE_IMAGE)?;
        if count > MAX_PIXELS {
            return Err(LARGE_IMAGE);
        }
        if count == 0 || pixels.len() != count as usize * 4 {
            return Err(BAD_IMAGE);
        }
        let mut rows = pixels
            .as_chunks_mut::<4>()
            .0
            .chunks_exact_mut(width as usize);
        while let Some(top) = rows.next() {
            let Some(bottom) = rows.next_back() else {
                // The middle row of an odd-height image stays in place.
                for pixel in top {
                    pixel[3] = 255;
                }
                break;
            };
            for (a, b) in top.iter_mut().zip(bottom) {
                std::mem::swap(a, b);
                a[3] = 255;
                b[3] = 255;
            }
        }
        Ok(Self::from_bgra(width, height, pixels))
    }

    // The archive and the paste path both store opaque BGRA. Match the
    // screenshot editor's white matte for formats with explicit alpha.
    fn flatten(pixel: &mut [u8; 4]) {
        let alpha = u32::from(pixel[3]);
        if alpha != 255 {
            for channel in &mut pixel[..3] {
                *channel = (255 - ((255 - u32::from(*channel)) * alpha + 127) / 255) as u8;
            }
            pixel[3] = 255;
        }
    }

    pub(super) fn from_encoded(format: image::ImageFormat, bytes: &[u8]) -> Result<Self, &'static str> {
        use image::{ImageDecoder, ImageReader};
        if bytes.len() > MAX_DIB_BYTES {
            return Err("图片数据过大");
        }
        let mut reader = ImageReader::with_format(std::io::Cursor::new(bytes), format);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(65_535);
        limits.max_image_height = Some(65_535);
        limits.max_alloc = Some(64 * 1024 * 1024);
        reader.limits(limits);
        let mut decoder = reader.into_decoder().map_err(|_| BAD_IMAGE)?;
        let (w, h) = decoder.dimensions();
        if w == 0 || h == 0 {
            return Err(BAD_IMAGE);
        }
        if u64::from(w) * u64::from(h) > u64::from(MAX_PIXELS) || decoder.total_bytes() > 64 * 1024 * 1024 {
            return Err(LARGE_IMAGE);
        }
        let orientation = decoder.orientation().ok();
        let mut image = image::DynamicImage::from_decoder(decoder).map_err(|_| BAD_IMAGE)?;
        if let Some(orientation) = orientation {
            image.apply_orientation(orientation);
        }
        let (width, height) = (image.width(), image.height());
        let mut pixels = image.into_rgba8().into_raw();
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
            Self::flatten(pixel);
        }
        Ok(Self::from_bgra(width, height, pixels))
    }

    pub(crate) fn from_dib(bytes: &[u8]) -> Result<Self, &'static str> {
        if bytes.len() > MAX_DIB_BYTES {
            return Err(LARGE_IMAGE);
        }
        let header = bytes.first_chunk::<INFO>().ok_or(BAD_IMAGE)?;
        let header_len = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
        let width = i32::from_le_bytes(header[4..8].try_into().unwrap());
        let signed_height = i32::from_le_bytes(header[8..12].try_into().unwrap());
        let depth = u16::from_le_bytes(header[14..16].try_into().unwrap());
        let declared = u32::from_le_bytes(header[20..24].try_into().unwrap()) as usize;
        let compression = u32::from_le_bytes(header[16..20].try_into().unwrap());
        if !matches!(header_len, INFO | 52 | 56 | 108 | 124)
            || bytes.len() < header_len
            || width <= 0
            || signed_height == 0
            || header[12..14] != 1u16.to_le_bytes()
            || !matches!(depth, 24 | 32)
            || header[32..36] != [0; 4] // No palette before the pixels.
        {
            return Err(BAD_IMAGE);
        }
        // BI_BITFIELDS masks follow the 40-byte header, but are part of
        // extended headers. Do not treat masks or color profiles as pixels.
        let mut offset = header_len;
        let mut alpha = false;
        let mut swap_rb = false;
        match compression {
            0 => {} // BI_RGB: the fourth byte is reserved.
            3 | 6 if depth == 32 => {
                let masks_end = if compression == 6 { 56 } else { 52 };
                if header_len == INFO {
                    offset = masks_end;
                } else if header_len < masks_end {
                    return Err(BAD_IMAGE);
                }
                let masks = bytes.get(INFO..offset).ok_or(BAD_IMAGE)?;
                let mask = |i: usize| u32::from_le_bytes(masks[i..i + 4].try_into().unwrap());
                swap_rb = match (mask(0), mask(4), mask(8)) {
                    (0xff0000, 0xff00, 0xff) => false,
                    (0xff, 0xff00, 0xff0000) => true,
                    _ => return Err(BAD_IMAGE),
                };
                if offset >= 56 {
                    alpha = match mask(12) {
                        0xff000000 => true,
                        0 if compression == 3 => false,
                        _ => return Err(BAD_IMAGE),
                    };
                }
            }
            _ => return Err(BAD_IMAGE),
        }
        let width = width as u32;
        let height = signed_height.unsigned_abs();
        let count = width
            .checked_mul(height)
            .filter(|&n| n <= MAX_PIXELS)
            .ok_or(LARGE_IMAGE)? as usize;
        // Each padded row is at most width * 4. Both the source and BGRA
        // destination are bounded by count * 4 before allocating either.
        let row = width as usize * usize::from(depth / 8);
        let stride = row.next_multiple_of(4);
        let size = stride * height as usize;
        let body = bytes.get(offset..).ok_or(BAD_IMAGE)?;
        if (declared != 0 && declared != size) || body.len() < size {
            return Err(BAD_IMAGE);
        }
        if header_len == 124 {
            let profile = u32::from_le_bytes(bytes[112..116].try_into().unwrap()) as usize;
            let length = u32::from_le_bytes(bytes[116..120].try_into().unwrap()) as usize;
            if length != 0 && (profile < offset + size || length > bytes.len().saturating_sub(profile)) {
                return Err(BAD_IMAGE);
            }
        }
        let mut pixels = Vec::with_capacity(count * 4);
        for y in 0..height as usize {
            let src_y = if signed_height < 0 {
                y
            } else {
                height as usize - 1 - y
            };
            let start = src_y * stride;
            let source = &body[start..start + row];
            if depth == 32 {
                pixels.extend_from_slice(source);
            } else {
                for &[b, g, r] in source.as_chunks::<3>().0 {
                    pixels.extend_from_slice(&[b, g, r, 255]);
                }
            }
        }
        if depth == 32 {
            for pixel in pixels.as_chunks_mut::<4>().0 {
                if swap_rb {
                    pixel.swap(0, 2);
                }
                if alpha {
                    Self::flatten(pixel);
                } else {
                    pixel[3] = 255;
                }
            }
        }
        Ok(Self::from_bgra(width, height, pixels))
    }

    pub(super) fn dib_size(&self) -> usize {
        INFO + self.pixels.len()
    }

    // Write directly to the private block, without a second full-size copy.
    pub(super) fn write_dib(&self, bytes: &mut [u8]) {
        let (header, body) = bytes.split_at_mut(INFO);
        header.fill(0);
        header[..4].copy_from_slice(&(INFO as u32).to_le_bytes());
        header[4..8].copy_from_slice(&self.width.to_le_bytes());
        header[8..12].copy_from_slice(&self.height.to_le_bytes());
        header[12..14].copy_from_slice(&1u16.to_le_bytes());
        header[14..16].copy_from_slice(&32u16.to_le_bytes());
        header[20..24].copy_from_slice(&(self.pixels.len() as u32).to_le_bytes());
        let row = self.width as usize * 4;
        for (dst, src) in body
            .chunks_exact_mut(row)
            .zip(self.pixels.chunks_exact(row).rev())
        {
            dst.copy_from_slice(src);
        }
    }
}

const DROP: usize = 20; // DROPFILES
pub(super) const MAX_DROP_BYTES: usize = 256 * 1024;
pub(super) const MAX_FILES: usize = 128;
const MAX_PATH_UNITS: usize = 32_767;
const BAD_DROP: &str = "文件列表无效或超出上限";

pub(super) fn read_files(bytes: &[u8]) -> Result<Vec<String>, &'static str> {
    if bytes.len() > MAX_DROP_BYTES || !bytes.len().is_multiple_of(2) {
        return Err(BAD_DROP);
    }
    let (header, _) = bytes.split_first_chunk::<DROP>().ok_or(BAD_DROP)?;
    let offset = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
    if offset < DROP || !offset.is_multiple_of(2) || header[16..] != 1u32.to_le_bytes() {
        return Err(BAD_DROP);
    }
    let list = bytes.get(offset..).ok_or(BAD_DROP)?;
    let mut files = Vec::new();
    let mut path = Vec::new();
    let mut units = list.as_chunks::<2>().0.iter();
    while let Some(&pair) = units.next() {
        let unit = u16::from_le_bytes(pair);
        if unit == 0 {
            if path.is_empty() {
                // The extra NUL ends a non-empty list. Accept zeroed allocation padding.
                if files.is_empty() || units.any(|&pair| pair != [0; 2]) {
                    return Err(BAD_DROP);
                }
                return Ok(files);
            }
            files.push(String::from_utf16(&path).map_err(|_| BAD_DROP)?);
            path.clear();
        } else if files.len() >= MAX_FILES || path.len() >= MAX_PATH_UNITS {
            return Err(BAD_DROP);
        } else {
            path.push(unit);
        }
    }
    Err(BAD_DROP)
}

pub(super) fn write_files(files: &[String]) -> Result<Vec<u8>, &'static str> {
    if files.is_empty() || files.len() > MAX_FILES {
        return Err(BAD_DROP);
    }
    let mut bytes = vec![0; DROP];
    bytes[..4].copy_from_slice(&(DROP as u32).to_le_bytes());
    bytes[16..20].copy_from_slice(&1u32.to_le_bytes());
    for path in files {
        if path.is_empty() {
            return Err(BAD_DROP);
        }
        for (index, unit) in path.encode_utf16().enumerate() {
            // Reserve this unit and both NULs before growing the buffer.
            if unit == 0 || index >= MAX_PATH_UNITS || bytes.len() > MAX_DROP_BYTES - 6 {
                return Err(BAD_DROP);
            }
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes.extend_from_slice(&[0; 2]);
    }
    bytes.extend_from_slice(&[0; 2]);
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interaction_a_sample_collision_never_inherits_a_pin_or_searchable_ocr() {
        use super::super::history::{Category, History, Item};
        let mut pixels = vec![0; 128 * 1024];
        pixels[3] = 1; // Normalized away as a reserved byte.
        let first = Bitmap::from_session_pixels(256, 128, pixels).unwrap();
        let mut dib = vec![0; first.dib_size()];
        first.write_dib(&mut dib);
        let same = Bitmap::from_dib(&dib).unwrap();
        assert!(!Arc::ptr_eq(&first.pixels, &same.pixels));
        assert_eq!(first, same);
        assert_eq!(first, first.clone());
        let mut changed = first.pixels().to_vec();
        changed[80] = 1; // Between the first and second sampled blocks.
        let collision = Bitmap::from_bgra(256, 128, changed);
        assert_eq!(first.fingerprint, collision.fingerprint);
        assert_ne!(first, collision);

        let item = |bitmap| Item::new(Content::Image(bitmap)).unwrap();
        let mut history = History::default();
        let id = history.insert(item(first)).unwrap();
        history.pin(id);
        let ocr = format!("{} ECHO ΟΣ İ", "本地".repeat(1024));
        assert!(history.remember_ocr(id, ocr.into()));
        assert!(
            history
                .insert_direct_in(item(collision.clone()), "", Category::Pinned)
                .is_err()
        );
        assert!(
            history
                .insert_direct_in(item(collision), "echo", Category::Image)
                .is_err()
        );
        assert_eq!(
            history
                .insert_direct_in(item(same), "echo", Category::Pinned)
                .unwrap(),
            id
        );
        let other = history.add("A".repeat(16_384) + "ECHO").unwrap();
        for query in ["本地", "ος", "\u{307}"] {
            assert_eq!(history.filtered(query), [id]);
        }
        assert_eq!(history.filtered("echo"), [id, other]);
        assert_eq!(history.len(), 2);
    }

    #[test]
    fn session_pixels_reuse_buffer_and_flip_odd_height_in_place() {
        let pixels = vec![
            1, 2, 3, 0, 4, 5, 6, 10, 7, 8, 9, 11, 10, 11, 12, 12, 13, 14, 15, 255, 16, 17, 18, 1,
        ];
        let allocation = pixels.as_ptr();
        let image = Bitmap::from_session_pixels(2, 3, pixels).unwrap();
        assert_eq!(image.pixels().as_ptr(), allocation);
        assert_eq!((image.width(), image.height()), (2, 3));
        let bottom = [1, 2, 3, 255, 4, 5, 6, 255];
        let middle = [7, 8, 9, 255, 10, 11, 12, 255];
        let top = [13, 14, 15, 255, 16, 17, 18, 255];
        assert_eq!(image.pixels().as_chunks::<8>().0, &[top, middle, bottom]);
        let mut dib = vec![0; image.dib_size()];
        image.write_dib(&mut dib);
        assert_eq!(&dib[8..12], &3i32.to_le_bytes());
        assert_eq!(dib[INFO..].as_chunks::<8>().0, &[bottom, middle, top]);
    }

    fn sample(depth: u16, height: i32, data: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0; INFO];
        bytes[..4].copy_from_slice(&(INFO as u32).to_le_bytes());
        bytes[4..8].copy_from_slice(&1i32.to_le_bytes());
        bytes[8..12].copy_from_slice(&height.to_le_bytes());
        bytes[12..14].copy_from_slice(&1u16.to_le_bytes());
        bytes[14..16].copy_from_slice(&depth.to_le_bytes());
        bytes.extend_from_slice(data);
        bytes
    }

    #[test]
    fn media_clip_dib_order_padding_and_opaque_round_trip() {
        let expected = [1, 2, 3, 255, 4, 5, 6, 255];
        let top = sample(24, -2, &[1, 2, 3, 77, 4, 5, 6, 88]);
        let bottom = sample(32, 2, &[4, 5, 6, 0, 1, 2, 3, 99]);
        let image = Bitmap::from_dib(&top).unwrap();
        assert_eq!((image.width(), image.height()), (1, 2));
        assert_eq!(image.pixels(), expected);
        assert_eq!(Bitmap::from_dib(&bottom).unwrap(), image);
        assert_eq!(image.pixels().as_ptr(), image.clone().pixels().as_ptr());
        let mut published = vec![0xaa; image.dib_size()];
        image.write_dib(&mut published);
        assert_eq!(&published[INFO..], &[4, 5, 6, 255, 1, 2, 3, 255]);
        assert_eq!(Bitmap::from_dib(&published).unwrap(), image);
        assert!(!format!("{:?}", Content::Image(image)).contains("255"));
    }

    #[test]
    fn media_clip_dib_rejects_invalid_lengths_and_layouts() {
        let valid = sample(32, 1, &[0; 4]);
        for len in 0..valid.len() {
            assert!(Bitmap::from_dib(&valid[..len]).is_err());
        }
        for (offset, value) in [
            (0, 124i32),
            (4, -1),
            (4, 9_000_001),
            (8, 0),
            (8, i32::MIN),
            (12, 0),
            (16, 3),
            (20, 8),
            (32, 1),
        ] {
            let mut bytes = valid.clone();
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            assert!(Bitmap::from_dib(&bytes).is_err());
        }
        assert!(Bitmap::from_dib(&sample(16, 1, &[0; 4])).is_err());
    }

    #[test]
    fn media_clip_files_preserve_strings_and_redact_debug() {
        let paths = vec![
            r"X:\测试\原文😀 .TXT".to_owned(),
            r"\\sample\共享\é.txt".to_owned(),
        ];
        let mut bytes = write_files(&paths).unwrap();
        assert_eq!(&bytes[..4], &20u32.to_le_bytes());
        assert_eq!(&bytes[16..20], &1u32.to_le_bytes());
        assert_eq!(&bytes[bytes.len() - 4..], &[0; 4]);
        assert_eq!(read_files(&bytes).unwrap(), paths);
        bytes.extend_from_slice(&[0; 8]);
        assert_eq!(read_files(&bytes).unwrap(), paths);
        for content in [Content::Files(paths), Content::Text("原文".to_owned())] {
            assert!(!format!("{content:?}").contains("原文"));
        }
    }

    #[test]
    fn media_clip_files_reject_bad_offsets_terminators_and_limits() {
        let valid = write_files(&["x".into()]).unwrap();
        assert!(read_files(&valid[..valid.len() - 2]).is_err());
        for (offset, value) in [(0, 18u32), (0, 21), (0, u32::MAX), (16, 0)] {
            let mut bytes = valid.clone();
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            assert!(read_files(&bytes).is_err());
        }
        let mut invalid = valid;
        invalid[DROP..DROP + 2].copy_from_slice(&0xd800u16.to_le_bytes());
        assert!(read_files(&invalid).is_err());
        let mut full = write_files(&vec!["x".to_owned(); MAX_FILES]).unwrap();
        assert_eq!(read_files(&full).unwrap().len(), MAX_FILES);
        full.truncate(full.len() - 2);
        full.extend_from_slice(&[b'y', 0, 0, 0, 0, 0]);
        assert!(read_files(&full).is_err());
        assert!(write_files(&["x\0y".into()]).is_err());
        assert!(write_files(&["x".repeat(MAX_PATH_UNITS + 1)]).is_err());
        assert!(write_files(&vec!["x".repeat(MAX_PATH_UNITS); 4]).is_err());
        assert!(read_files(&vec![0; MAX_DROP_BYTES + 2]).is_err());
    }
}
