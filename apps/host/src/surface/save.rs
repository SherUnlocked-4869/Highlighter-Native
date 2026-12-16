//! Encode the cropped DIB directly. Never reopen a path for overwrite or cleanup.
use super::dib;
use std::{
    fs::{File, OpenOptions},
    io::{self, BufWriter, Write},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
};
use windows_sys::Win32::{
    Foundation::{ERROR_SHARING_VIOLATION, GENERIC_WRITE, SYSTEMTIME},
    Graphics::Gdi::{BI_RGB, BITMAPINFOHEADER},
    Storage::FileSystem::{
        DELETE, FILE_DISPOSITION_INFO, FileDispositionInfo, SetFileInformationByHandle,
    },
    System::SystemInformation::GetLocalTime,
};

struct Image<'a> {
    width: u32,
    height: u32,
    bottom_up: bool,
    pixels: &'a [u8],
}

impl<'a> Image<'a> {
    fn parse(bytes: &'a [u8]) -> Option<Self> {
        const HEADER: usize = size_of::<BITMAPINFOHEADER>();
        let (header, pixels) = bytes.split_first_chunk::<HEADER>()?;
        // The full header is present, all fields are integers, alignment is not assumed.
        let h = unsafe { header.as_ptr().cast::<BITMAPINFOHEADER>().read_unaligned() };
        let width = u32::try_from(h.biWidth).ok()?;
        let height = h.biHeight.unsigned_abs();
        let count = width.checked_mul(height)?;
        if h.biSize != HEADER as u32
            || h.biPlanes != 1
            || h.biBitCount != 32
            || h.biCompression != BI_RGB
            || h.biClrUsed != 0
            || !(1..=33_554_432).contains(&count)
            || pixels.len() != count as usize * 4
            || (h.biSizeImage != 0 && h.biSizeImage as usize != pixels.len())
        {
            return None;
        }
        Some(Self {
            width,
            height,
            bottom_up: h.biHeight > 0,
            pixels,
        })
    }

    fn encode(&self, output: impl Write) -> Result<(), png::EncodingError> {
        let mut encoder = png::Encoder::new(
            CheckedOutput {
                inner: output,
                failed: false,
            },
            self.width,
            self.height,
        );
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header()?;
        let mut stream = writer.stream_writer()?;
        let stride = self.width as usize * 4;
        let mut row = vec![0; stride];
        let mut rows = self.pixels.chunks_exact(stride);
        while let Some(source) = if self.bottom_up {
            rows.next_back()
        } else {
            rows.next()
        } {
            row.copy_from_slice(source);
            for pixel in row.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
            stream.write_all(&row)?;
        }
        stream.finish()?;
        writer.finish()
    }
}

// png 0.18.1 may flush the last compressed chunk from ChunkWriter::drop.
// Keep its first write failure visible even if the later IEND write succeeds.
struct CheckedOutput<W> {
    inner: W,
    failed: bool,
}
impl<W: Write> Write for CheckedOutput<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.inner
            .write_all(bytes)
            .inspect_err(|_| self.failed = true)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.failed {
            return Err(io::Error::other("PNG chunk write failed"));
        }
        self.inner.flush()
    }
}

fn reserve(directory: &Path) -> Result<(PathBuf, File), &'static str> {
    let mut t = SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut t) };
    let name = format!(
        "Highlighter-{:04}{:02}{:02}-{:02}{:02}{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    );
    let mut options = OpenOptions::new();
    options
        .write(true)
        .create_new(true)
        .access_mode(GENERIC_WRITE | DELETE)
        .share_mode(0);
    for n in 0..1000 {
        let path = directory.join(if n == 0 {
            format!("{name}.png")
        } else {
            format!("{name}-{n}.png")
        });
        match options.open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error)
                if error.kind() == io::ErrorKind::AlreadyExists
                    || error.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) =>
            {
                continue;
            }
            Err(_) => return Err("无法创建截图文件"),
        }
    }
    Err("截图文件重名，请稍后保存")
}

pub(super) fn png(image: dib::Packed, directory: &Path) -> Result<PathBuf, &'static str> {
    image
        .inspect(|bytes| {
            let image = Image::parse(bytes).ok_or("截图格式无效")?;
            let (path, file) = reserve(directory)?;
            if image
                .encode(BufWriter::with_capacity(64 * 1024, &file))
                .is_ok()
                && file.sync_all().is_ok()
            {
                return Ok(path);
            }
            // Mark only our exclusive, newly created file for deletion on close.
            let discard = FILE_DISPOSITION_INFO { DeleteFile: true };
            let marked = unsafe {
                SetFileInformationByHandle(
                    file.as_raw_handle(),
                    FileDispositionInfo,
                    (&raw const discard).cast(),
                    size_of::<FILE_DISPOSITION_INFO>() as u32,
                )
            };
            if marked == 0 {
                Err("保存失败，未能清理残缺文件")
            } else {
                Err("截图写入失败")
            }
        })
        .ok_or("无法读取截图")?
}

#[test]
fn saved_selection_png() {
    use std::io::Cursor;
    let top = [3, 2, 1, 255, 6, 5, 4, 127];
    let bottom = [9, 8, 7, 0, 12, 11, 10, 239];
    for (height, rows) in [(-2_i32, [top, bottom]), (2_i32, [bottom, top])] {
        let mut dib = vec![0_u8; 40];
        dib[0..4].copy_from_slice(&40_u32.to_le_bytes());
        dib[4..8].copy_from_slice(&2_i32.to_le_bytes());
        dib[8..12].copy_from_slice(&height.to_le_bytes());
        dib[12..16].copy_from_slice(&[1, 0, 32, 0]);
        for row in rows {
            dib.extend_from_slice(&row);
        }
        let mut encoded = Vec::new();
        Image::parse(&dib).unwrap().encode(&mut encoded).unwrap();
        let mut reader = png::Decoder::new(Cursor::new(encoded)).read_info().unwrap();
        let mut rgba = [0; 16];
        let frame = reader.next_frame(&mut rgba).unwrap();
        reader.finish().unwrap();
        assert_eq!(
            (frame.width, frame.height, frame.color_type),
            (2, 2, png::ColorType::Rgba)
        );
        assert_eq!(
            rgba,
            [1, 2, 3, 255, 4, 5, 6, 127, 7, 8, 9, 0, 10, 11, 12, 239]
        );
        dib.pop();
        assert!(Image::parse(&dib).is_none());
    }
}
