//! The cache accepts only the single-frame lossless WebP profile we write.
use image_webp::{ColorType, WebPDecoder, WebPEncoder};
use std::io::Cursor;

pub(super) const MAX_PAYLOAD: usize = 2 * 1024 * 1024;

fn pixel_bytes(w: u32, h: u32) -> Option<usize> {
    if !(1..=960).contains(&w) || !(1..=480).contains(&h) {
        return None;
    }
    Some((w * h * 4) as usize)
}

// image-webp 0.2.5 writes this fixed prefix after the VP8L dimensions:
// subtract green, constant predictor, no color cache or meta-Huffman groups.
// Restricting it before decoding also bounds allocations for entropy tables.
const TRANSFORMS: [u8; 5] = [0xcd, 0x55, 0x20, 0x22, 0x02];

fn check_frame(bytes: &[u8]) -> Option<()> {
    if !(31..=MAX_PAYLOAD).contains(&bytes.len())
        || &bytes[..4] != b"RIFF"
        || &bytes[8..16] != b"WEBPVP8L"
        || bytes[20] != 0x2f
        || bytes[25..30] != TRANSFORMS
    {
        return None;
    }
    let riff = u32::from_le_bytes(bytes[4..8].try_into().ok()?) as usize;
    let frame = u32::from_le_bytes(bytes[16..20].try_into().ok()?) as usize;
    if riff != bytes.len() - 8
        || frame > MAX_PAYLOAD
        || frame + (frame & 1) != bytes.len() - 20
        || (frame & 1 != 0 && bytes.last() != Some(&0))
    {
        return None;
    }
    Some(())
}

fn opaque(pixels: &[u8]) -> bool {
    pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255)
}

fn swap_red_blue(pixels: &mut [u8]) {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
}

pub(super) fn encode(w: u32, h: u32, bgra: &mut [u8]) -> Option<Vec<u8>> {
    if pixel_bytes(w, h)? != bgra.len() || !opaque(bgra) {
        return None;
    }
    // The worker owns this tile until delivery. Avoid a second full pixel
    // buffer and restore the display order even when encoding fails.
    let mut bytes = Vec::new();
    swap_red_blue(bgra);
    let result = WebPEncoder::new(&mut bytes).encode(bgra, w, h, ColorType::Rgba8);
    swap_red_blue(bgra);
    result.ok()?;
    check_frame(&bytes)?;
    Some(bytes)
}

pub(super) fn decode(w: u32, h: u32, bytes: &[u8]) -> Option<Vec<u8>> {
    let len = pixel_bytes(w, h)?;
    check_frame(bytes)?;
    let mut decoder = WebPDecoder::new(Cursor::new(bytes)).ok()?;
    // RGBA lets the decoder write directly into the final allocation.
    if decoder.dimensions() != (w, h) || !decoder.has_alpha() {
        return None;
    }
    let mut bgra = vec![0; len];
    decoder.read_image(&mut bgra).ok()?;
    if !opaque(&bgra) {
        return None;
    }
    swap_red_blue(&mut bgra);
    Some(bgra)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_is_opaque_and_lossless() {
        let bgra = [23, 97, 183, 255, 240, 0, 1, 255, 255, 255, 255, 255].repeat(5);
        let mut tile = bgra.clone();
        let bytes = encode(3, 5, &mut tile).unwrap();
        assert_eq!(tile, bgra);
        assert_eq!(decode(3, 5, &bytes).unwrap(), bgra);
        assert!(decode(5, 3, &bytes).is_none());
        let mut rgba = vec![0; bgra.len()];
        WebPDecoder::new(Cursor::new(bytes))
            .unwrap()
            .read_image(&mut rgba)
            .unwrap();
        assert_eq!(&rgba[..4], &[183, 97, 23, 255]);
    }

    #[test]
    fn reject_invalid_size_and_nonopaque_pixels() {
        assert!(encode(0, 1, &mut []).is_none());
        assert!(encode(1, 1, &mut [255; 3]).is_none());
        assert!(encode(961, 1, &mut [255; 961 * 4]).is_none());
        assert!(encode(1, 481, &mut [255; 481 * 4]).is_none());
        assert!(encode(1, 1, &mut [0; 4]).is_none());
        let mut bytes = Vec::new();
        WebPEncoder::new(&mut bytes)
            .encode(&[0; 4], 1, 1, ColorType::Rgba8)
            .unwrap();
        assert!(decode(1, 1, &bytes).is_none());
    }

    #[test]
    fn reject_truncation_and_foreign_profiles() {
        let bytes = encode(1, 1, &mut [255; 4]).unwrap();
        assert_eq!(decode(1, 1, &bytes).unwrap(), [255; 4]);
        for size in 0..bytes.len() {
            assert!(decode(1, 1, &bytes[..size]).is_none());
        }
        for (index, mask) in [(4, 1), (15, 1), (16, 2), (21, 1), (24, 16), (29, 128)] {
            let mut corrupted = bytes.clone();
            corrupted[index] ^= mask;
            assert!(decode(1, 1, &corrupted).is_none());
        }
    }
}
