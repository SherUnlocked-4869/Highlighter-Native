//! Additional transformations and seven-segment controls for ocr-bench.
use super::*;
use ocr_sample::{H, W};
impl Image {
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

impl Case {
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
