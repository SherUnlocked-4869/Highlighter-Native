//! Fixed, synthetic 480x100 fixtures. No desktop DC, external files or user text.
use std::{io, marker::PhantomData, ptr::null_mut};
use windows::{
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Storage::Streams::DataWriter,
    Win32::System::WinRT::*,
};
use windows_sys::{Win32::Graphics::Gdi::*, core::w};
pub const W: usize = 480;
pub const H: usize = 100;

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
}

pub struct Case {
    pub id: &'static str,
    pub expected: &'static str,
    pub image: Image,
}
impl Case {
    pub fn normal(id: &'static str, text: &'static str, height: i32, gray: u8) -> io::Result<Self> {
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
}
pub fn fixed() -> io::Result<Case> {
    Case::normal("digits54", "012345", 54, 0)
}

// RoUninitialize must run on the initializing thread and after releasing WinRT objects.
pub struct Runtime(PhantomData<*mut ()>);
impl Runtime {
    pub fn start() -> windows::core::Result<Self> {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
        }
        Ok(Self(PhantomData))
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

pub fn bitmap(image: &Image) -> windows::core::Result<SoftwareBitmap> {
    let writer = DataWriter::new()?;
    writer.WriteBytes(&image.pixels)?;
    SoftwareBitmap::CreateCopyFromBuffer(
        &writer.DetachBuffer()?,
        BitmapPixelFormat::Gray8,
        image.width as _,
        image.height as _,
    )
}
