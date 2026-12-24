//! Encode the detached bottom-up DIB row by row on the save worker.
//! Never reopen a path for overwrite or cleanup.
use super::Snapshot;
use std::{
    fs::{File, OpenOptions},
    io::{self, BufWriter, Write},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
};
use windows_sys::Win32::{
    Foundation::{ERROR_SHARING_VIOLATION, GENERIC_READ, GENERIC_WRITE},
    Storage::FileSystem::{
        DELETE, FILE_DISPOSITION_INFO, FileDispositionInfo, SetFileInformationByHandle,
    },
};

struct Image<'a> {
    alpha: bool,
    top: bool,
    width: u32,
    height: u32,
    pixels: &'a [u8],
}

impl<'a> Image<'a> {
    fn from_frame((width, height, pixels): (u32, u32, &'a [u8])) -> Option<Self> {
        let count = width.checked_mul(height)?;
        if !(1..=33_554_432).contains(&count) || pixels.len() != count as usize * 4 {
            return None;
        }
        Some(Self {
            alpha: false,
            top: false,
            width,
            height,
            pixels,
        })
    }

    fn encode(&self, output: impl Write) -> Result<(), png::EncodingError> {
        self.encode_with(output, None)
    }

    fn encode_with(
        &self,
        output: impl Write,
        extra: Option<&mut dyn FnMut() -> io::Result<(png::chunk::ChunkType, Vec<u8>)>>,
    ) -> Result<(), png::EncodingError> {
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
        for y in 0..self.height as usize {
            let i = if self.top {
                y
            } else {
                self.height as usize - 1 - y
            } * stride;
            let source = &self.pixels[i..i + stride];
            let input = source.as_chunks::<4>().0;
            for (out, &[b, g, r, a]) in row.as_chunks_mut::<4>().0.iter_mut().zip(input) {
                // GDI can leave X at zero, even for solid redaction marks.
                *out = [r, g, b, if self.alpha { a } else { 255 }];
            }
            stream.write_all(&row)?;
        }
        stream.finish()?;
        if let Some(extra) = extra {
            let (name, data) = extra()?;
            writer.write_chunk(name, &data)?;
        }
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

fn reserve(
    directory: &Path,
    name: &str,
    mut reuse: bool,
) -> Result<(PathBuf, File, bool), &'static str> {
    let mut options = OpenOptions::new();
    options
        .write(true)
        .create_new(true)
        .access_mode(GENERIC_WRITE | DELETE | if reuse { GENERIC_READ } else { 0 })
        .share_mode(0);
    for n in 0..1000 {
        let path = directory.join(if n == 0 {
            format!("{name}.png")
        } else {
            format!("{name}-{n}.png")
        });
        let opened = options.open(&path).or_else(|error| {
            // A write-only destination must still work if history is enabled.
            if reuse && error.kind() == io::ErrorKind::PermissionDenied {
                reuse = false;
                options.access_mode(GENERIC_WRITE | DELETE).open(&path)
            } else {
                Err(error)
            }
        });
        match opened {
            Ok(file) => return Ok((path, file, reuse)),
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

pub(super) fn encode_png(snapshot: &Snapshot, output: impl Write) -> io::Result<()> {
    encode_frame(snapshot.frame(), snapshot.alpha, false, output)
}

pub(super) fn encode_frame(
    frame: (u32, u32, &[u8]),
    alpha: bool,
    top: bool,
    output: impl Write,
) -> io::Result<()> {
    let mut image = Image::from_frame(frame).ok_or(io::Error::other("截图格式无效"))?;
    image.alpha = alpha;
    image.top = top;
    image.encode(output).map_err(io::Error::other)
}

// Only a history revision may carry editor state. Wait until the final
// IDAT has been written so its exact encoded bytes can authenticate it.
pub(super) fn encode_revision(
    frame: (u32, u32, &[u8]),
    alpha: bool,
    top: bool,
    output: impl Write,
    mut extra: impl FnMut() -> io::Result<(png::chunk::ChunkType, Vec<u8>)>,
) -> io::Result<()> {
    let mut image = Image::from_frame(frame).ok_or(io::ErrorKind::InvalidInput)?;
    image.alpha = alpha;
    image.top = top;
    image
        .encode_with(output, Some(&mut extra))
        .map_err(io::Error::other)
}

pub(super) fn quick_png(
    directory: &Path,
    long: bool,
    encode: impl FnOnce(BufWriter<&File>) -> io::Result<()>,
) -> Result<PathBuf, &'static str> {
    write_new_png(directory, long, false, encode).map(|(path, _)| path)
}

// Keep the just-written handle exclusively open until the history writer
// finishes. This avoids another compression pass and never reopens by name.
pub(super) fn write_new_png(
    directory: &Path,
    long: bool,
    reuse: bool,
    encode: impl FnOnce(BufWriter<&File>) -> io::Result<()>,
) -> Result<(PathBuf, Option<File>), &'static str> {
    let name = crate::settings::output::file_stem(long);
    write_named_png(directory, &name, reuse, encode)
}

#[cfg(test)]
pub(super) fn sample_png(
    directory: &Path,
    reuse: bool,
    encode: impl FnOnce(BufWriter<&File>) -> io::Result<()>,
) -> Result<(PathBuf, Option<File>), &'static str> {
    write_named_png(directory, "synthetic", reuse, encode)
}

fn write_named_png(
    directory: &Path,
    name: &str,
    reuse: bool,
    encode: impl FnOnce(BufWriter<&File>) -> io::Result<()>,
) -> Result<(PathBuf, Option<File>), &'static str> {
    let (path, file, readable) = reserve(directory, name, reuse)?;
    let encoded = encode(BufWriter::with_capacity(64 * 1024, &file));
    if encoded.is_ok() && file.sync_all().is_ok() {
        return Ok((path, readable.then_some(file)));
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
}

#[cfg(test)]
fn round_trip(width: u32, height: u32, pixels: &[u8]) -> Vec<u8> {
    let mut encoded = Vec::new();
    Image::from_frame((width, height, pixels))
        .unwrap()
        .encode(&mut encoded)
        .unwrap();
    let mut reader = png::Decoder::new(std::io::Cursor::new(encoded))
        .read_info()
        .unwrap();
    let mut rgba = vec![0; pixels.len()];
    let frame = reader.next_frame(&mut rgba).unwrap();
    reader.finish().unwrap();
    assert_eq!(
        (frame.width, frame.height, frame.color_type, frame.bit_depth),
        (width, height, png::ColorType::Rgba, png::BitDepth::Eight)
    );
    rgba
}

#[test]
fn saved_selection_png() {
    let pixels = [9, 8, 7, 255, 12, 11, 10, 255, 3, 2, 1, 255, 6, 5, 4, 255];
    let rgba = round_trip(2, 2, &pixels);
    assert_eq!(
        rgba,
        [1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255]
    );
    assert!(Image::from_frame((2, 2, &pixels[..15])).is_none());
}

#[test]
fn tool_batch_png_opaque_rows() {
    let bottom = [11, 27, 90, 0, 18, 88, 36, 127, 0, 0, 0, 0];
    let top = [44, 13, 57, 255, 1, 2, 3, 1, 0, 0, 255, 75];
    let rgba = round_trip(3, 2, [bottom, top].as_flattened());
    assert_eq!(rgba[..12], [57, 13, 44, 255, 3, 2, 1, 255, 255, 0, 0, 255]);
    assert_eq!(rgba[12..], [90, 27, 11, 255, 36, 88, 18, 255, 0, 0, 0, 255]);
}
