//! Fixed, synthetic 480x100 fixtures. No desktop DC, external files or user text.
use super::*;
use std::ptr::null_mut;
use windows_sys::{Win32::Graphics::Gdi::*, core::w};
const W: usize = 480;
const H: usize = 100;

pub struct Image {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}
impl Image {
    pub fn fingerprint(&self) -> u64 {
        self.pixels.iter().fold(0xcbf29ce484222325, |v, &p| {
            (v ^ u64::from(p)).wrapping_mul(0x100000001b3)
        })
    }
    // Whole-image operations. No reference text, OCR output or glyph lookup.
    pub fn normalize_double(&self) -> Self {
        let lo = *self.pixels.iter().min().unwrap();
        let hi = *self.pixels.iter().max().unwrap();
        let mut p = Vec::with_capacity(self.pixels.len() * 4);
        for row in self.pixels.chunks_exact(self.width) {
            for _ in 0..2 {
                for &c in row {
                    let value = if hi == lo {
                        c
                    } else {
                        (u16::from(c - lo) * 255 / u16::from(hi - lo)) as u8
                    };
                    p.extend([value, value]);
                }
            }
        }
        Self {
            width: self.width * 2,
            height: self.height * 2,
            pixels: p,
        }
    }
    pub fn half(&self) -> Self {
        let mut pixels = Vec::with_capacity(self.pixels.len() / 4);
        for pair in self.pixels.chunks_exact(self.width * 2) {
            for x in (0..self.width - 1).step_by(2) {
                let sum = [x, x + 1, self.width + x, self.width + x + 1]
                    .into_iter()
                    .map(|i| u16::from(pair[i]))
                    .sum::<u16>();
                pixels.push(((sum + 2) / 4) as u8);
            }
        }
        Self {
            width: self.width / 2,
            height: self.height / 2,
            pixels,
        }
    }
}

pub struct Case {
    pub id: &'static str,
    pub expected: &'static str,
    pub image: Image,
}
impl Case {
    fn normal(id: &'static str, text: &'static str, height: i32, gray: u8) -> io::Result<Self> {
        let value = platform_win::wide(text);
        let face = if text.is_ascii() {
            w!("Arial")
        } else {
            w!("Microsoft YaHei UI")
        };
        let image = unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return Err(io::Error::other("memory DC"));
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: W as _,
                    biHeight: -(H as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            let font = CreateFontW(
                -height,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET.into(),
                0,
                0,
                ANTIALIASED_QUALITY.into(),
                0,
                face,
            );
            let success = !bitmap.is_null()
                && !font.is_null()
                && !bits.is_null()
                && !SelectObject(dc, bitmap).is_null()
                && !SelectObject(dc, font).is_null()
                && PatBlt(dc, 0, 0, W as _, H as _, WHITENESS) != 0
                && SetTextColor(dc, 0x010101 * u32::from(gray)) != CLR_INVALID
                && TextOutW(dc, 45, 14, value.as_ptr(), (value.len() - 1) as i32) != 0
                && GdiFlush() != 0;
            let pixels = success.then(|| {
                std::slice::from_raw_parts(bits.cast::<u32>(), W * H)
                    .iter()
                    .map(|&p| ((p >> 8) & 255) as u8)
                    .collect::<Vec<u8>>()
            });
            DeleteDC(dc);
            DeleteObject(font);
            DeleteObject(bitmap);
            let pixels = pixels
                .filter(|p| p.iter().any(|&v| v < 255))
                .ok_or(io::Error::other("empty GDI sample"))?;
            Image {
                width: W,
                height: H,
                pixels,
            }
        };
        Ok(Self {
            id,
            expected: text,
            image,
        })
    }

    // Seven-segment glyphs are used exclusively by the image generator.
    pub(super) fn digital(id: &'static str, text: &'static str) -> Self {
        let masks = [0x3f, 0x06, 0x5b, 0x4f, 0x66, 0x6d, 0x7d, 0x07, 0x7f, 0x6f];
        let mut pixels = vec![255; W * H];
        for (j, digit) in text.bytes().enumerate() {
            let mask = masks[usize::from(digit - b'0')];
            for (i, (x, y, w, h)) in [
                (0, 0, 40, 6),
                (34, 0, 6, 35),
                (34, 35, 6, 35),
                (0, 64, 40, 6),
                (0, 35, 6, 35),
                (0, 0, 6, 35),
                (0, 32, 40, 6),
            ]
            .into_iter()
            .enumerate()
            {
                if mask & (1 << i) != 0 {
                    for row in y..y + h {
                        let at = (15 + row) * W + 50 + j * 60 + x;
                        pixels[at..at + w].fill(0);
                    }
                }
            }
        }
        Self {
            id,
            expected: text,
            image: Image {
                width: W,
                height: H,
                pixels,
            },
        }
    }
}
pub fn fixed() -> io::Result<Case> {
    Case::normal("digits54", "012345", 54, 0)
}
pub fn cases() -> io::Result<Vec<Case>> {
    Ok(vec![
        fixed()?,
        Case::normal("digits16", "908172", 16, 0)?,
        Case::normal("zh14", "截图标注", 14, 0)?,
        Case::normal("zh24", "截图标注", 24, 0)?,
        Case::normal("zh42", "截图标注", 42, 0)?,
        Case::normal("en14", "Highlighter 2026", 14, 0)?,
        Case::normal("en28", "Highlighter 2026", 28, 0)?,
        Case::normal("dim18", "Native 2468", 18, 218)?,
        Case::digital("led1", "012345"),
        Case::digital("led2", "908172"),
        Case::digital("led3", "654320"),
    ])
}

#[test]
fn pure_resizing() {
    let source = Image {
        pixels: vec![180, 190, 200, 210],
        width: 2,
        height: 2,
    };
    assert_eq!(source.half().pixels, [195]);
    let double = source.normalize_double();
    assert_eq!((double.width, double.height), (4, 4));
    assert_eq!(double.half().pixels, [0, 85, 170, 255]);
}
#[test]
fn same_fixture_same_bytes() {
    let a = Case::digital("one", "012345");
    let b = Case::digital("two", "012345");
    assert_eq!(a.image.fingerprint(), b.image.fingerprint());
    assert_ne!(
        a.image.fingerprint(),
        Case::digital("three", "654320").image.fingerprint()
    );
}
