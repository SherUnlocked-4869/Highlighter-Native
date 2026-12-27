//! PNG rows for local OCR and PDF export. History writes RGB and RGBA only.
//! Keep the decoder and one scratch row, even for a full-length scrolling capture.
use super::*;

pub(in crate::surface) struct RgbRows {
    reader: png::Reader<io::BufReader<fs::File>>,
    width: usize,
    opaque: Vec<u8>,
    left: u32,
}

impl Item {
    /// Hold the exact head the export dialog showed. The source may still
    /// exist as an older revision after another editor publishes an update.
    pub(super) fn checked_head(&self) -> io::Result<fs::File> {
        let file = self.checked_png()?;
        if !self.head_unchanged() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(file)
    }

    pub(super) fn head_unchanged(&self) -> bool {
        self.original().is_some()
            && self
                .revisions()
                .is_some_and(|v| v.last().copied().unwrap_or(1) == self.version)
    }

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
        let mut rows = self.rgb_input()?;
        for y in 0..self.height {
            consume(y, rows.next()?)?;
        }
        rows.finish()
    }

    /// Pull rows from the same checked decoder across successive PDF pages.
    pub(in crate::surface) fn rgb_input(&self) -> io::Result<RgbRows> {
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
        let reader = png.read_info().map_err(|_| invalid())?;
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
        Ok(RgbRows {
            reader,
            width,
            opaque: if alpha { vec![0; width * 3] } else { vec![] },
            left: self.height,
        })
    }
}

impl RgbRows {
    pub(in crate::surface) fn next(&mut self) -> io::Result<&[u8]> {
        let invalid = || io::Error::from(io::ErrorKind::InvalidData);
        self.left = self.left.checked_sub(1).ok_or_else(invalid)?;
        let row = self
            .reader
            .next_row()
            .map_err(|_| invalid())?
            .ok_or_else(invalid)?;
        if self.opaque.is_empty() {
            return (row.data().len() == self.width * 3)
                .then(|| row.data())
                .ok_or_else(invalid);
        }
        if row.data().len() != self.width * 4 {
            return Err(invalid());
        }
        for (dest, src) in self
            .opaque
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
        Ok(&self.opaque)
    }

    pub(in crate::surface) fn finish(mut self) -> io::Result<()> {
        if self.left != 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.reader
            .finish()
            .map_err(|_| io::ErrorKind::InvalidData.into())
    }
}
