//! Transient dialog and decoder for the tray's local-image action.
use image::{ImageDecoder, ImageFormat, ImageReader};
use std::{
    ffi::OsString,
    io::{BufReader, Read, Write},
    os::windows::ffi::OsStringExt,
    path::PathBuf,
};
use windows_sys::Win32::{
    Foundation::POINT,
    UI::{Controls::Dialogs::*, WindowsAndMessaging::GetCursorPos},
};

const CANCEL: u8 = 0;
const OPAQUE: u8 = 1;
const ALPHA: u8 = 2;
const LARGE: u8 = 3;
const INVALID: u8 = 4;

fn pick() -> Result<(PathBuf, POINT), u8> {
    let mut path = vec![0u16; 32768];
    let filter = platform_win::wide(&format!(
        "{}\0*.png;*.jpg;*.jpeg;*.webp;*.bmp\0", platform_win::locale::tr("图片")
    ));
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as _,
        lpstrFilter: filter.as_ptr(),
        nFilterIndex: 1,
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as _,
        Flags: OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_EXPLORER
            | OFN_HIDEREADONLY
            | OFN_DONTADDTORECENT,
        ..Default::default()
    };
    let mut point = POINT::default();
    unsafe {
        if GetOpenFileNameW(&mut dialog) == 0 {
            return Err(if CommDlgExtendedError() == 0 {
                CANCEL
            } else {
                INVALID
            });
        }
        if GetCursorPos(&mut point) == 0 {
            return Err(INVALID);
        }
    }
    let end = path.iter().position(|&v| v == 0).ok_or(INVALID)?;
    Ok((OsString::from_wide(&path[..end]).into(), point))
}

fn decode() -> Result<(image::RgbaImage, POINT, bool), u8> {
    let (path, point) = pick()?;
    let file = std::fs::File::open(path).map_err(|_| INVALID)?;
    let info = file.metadata().map_err(|_| INVALID)?;
    if !info.is_file() {
        return Err(INVALID);
    }
    if info.len() > 128 * 1024 * 1024 {
        return Err(LARGE);
    }
    let mut reader = ImageReader::new(BufReader::new(file))
        .with_guessed_format()
        .map_err(|_| INVALID)?;
    if !matches!(
        reader.format(),
        Some(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Bmp)
    ) {
        return Err(INVALID);
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(65535);
    limits.max_image_height = Some(65535);
    limits.max_alloc = Some(160 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| INVALID)?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || w.max(h) > 65535 || u64::from(w) * u64::from(h) > 33_554_432 {
        return Err(LARGE);
    }
    let orientation = decoder.orientation().ok();
    let mut decoded = image::DynamicImage::from_decoder(decoder).map_err(|_| INVALID)?;
    if let Some(orientation) = orientation {
        decoded.apply_orientation(orientation);
    }
    let mut pixels = decoded.into_rgba8();
    let mut alpha = false;
    for p in pixels.pixels_mut() {
        p.0.swap(0, 2);
        let a = u32::from(p.0[3]);
        if a != 255 {
            alpha = true;
            for channel in &mut p.0[..3] {
                *channel = ((u32::from(*channel) * a + 127) / 255) as u8;
            }
        }
    }
    Ok((pixels, point, alpha))
}

pub(super) fn open() {
    let mut request = [0u8; 5];
    if std::io::stdin().read_exact(&mut request).is_err() || &request != b"HLPF1" {
        return;
    }
    let mut out = std::io::stdout().lock();
    let (image, point, alpha) = match decode() {
        Ok(image) => image,
        Err(status) => {
            let _ = out.write_all(&[status]);
            return;
        }
    };
    let _ = out
        .write_all(&[if alpha { ALPHA } else { OPAQUE }])
        .and_then(|_| out.write_all(&image.width().to_le_bytes()))
        .and_then(|_| out.write_all(&image.height().to_le_bytes()))
        .and_then(|_| out.write_all(&point.x.to_le_bytes()))
        .and_then(|_| out.write_all(&point.y.to_le_bytes()))
        .and_then(|_| out.write_all(image.as_raw()));
}
