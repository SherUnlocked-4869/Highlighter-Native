//! PNG rows for local OCR and PDF export. History writes RGB and RGBA only.
//! Keep the decoder and one scratch row, even for a full-length scrolling capture.
use super::*;
impl Item {
    pub(super) fn checked_png(&self) -> io::Result<fs::File> {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        let file = fs::File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(self.path("png")?)?;
        if Identity::read(&file, false)? != (self.bytes, self.file) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(file)
    }

    pub(in crate::surface) fn rgb_rows(
        &self,
        mut consume: impl FnMut(u32, &[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        let invalid = || io::Error::from(io::ErrorKind::InvalidData);
        if self.bytes > 140 * 1024 * 1024 || self.width > 262_144 {
            return Err(invalid());
        }
        let file = self.checked_png()?;
        let mut png = png::Decoder::new_with_limits(
            io::BufReader::new(file),
            png::Limits {
                bytes: 8 * 1024 * 1024,
            },
        );
        png.set_ignore_text_chunk(true);
        png.set_ignore_iccp_chunk(true);
        let mut reader = png.read_info().map_err(|_| invalid())?;
        let info = reader.info();
        if info.width != self.width
            || info.height != self.height
            || info.interlaced
            || info.animation_control.is_some()
        {
            return Err(invalid());
        }
        let alpha = match reader.output_color_type() {
            (png::ColorType::Rgb, png::BitDepth::Eight) => false,
            (png::ColorType::Rgba, png::BitDepth::Eight) => true,
            _ => return Err(invalid()),
        };
        let width = self.width as usize;
        let mut opaque = if alpha { vec![0u8; width * 3] } else { vec![] };
        for y in 0..self.height {
            let row = reader
                .next_row()
                .map_err(|_| invalid())?
                .ok_or_else(invalid)?;
            if alpha {
                if row.data().len() != width * 4 {
                    return Err(invalid());
                }
                for (dest, src) in opaque
                    .as_chunks_mut::<3>()
                    .0
                    .iter_mut()
                    .zip(row.data().as_chunks::<4>().0)
                {
                    let a = u32::from(src[3]);
                    if a == 255 {
                        dest.copy_from_slice(&src[..3]);
                    } else {
                        for i in 0..3 {
                            dest[i] = (255 - (255 - u32::from(src[i])) * a / 255) as u8;
                        }
                    }
                }
                consume(y, &opaque)?;
            } else {
                if row.data().len() != width * 3 {
                    return Err(invalid());
                }
                consume(y, row.data())?;
            }
        }
        reader.finish().map_err(|_| invalid())
    }
}
