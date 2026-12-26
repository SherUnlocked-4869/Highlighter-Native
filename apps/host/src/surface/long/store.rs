//! Store only new strips. Small captures stay in memory. Bigger ones spill
//! into one exclusive delete-on-close file. PNG output streams by scanline.
use super::*;
use std::{
    collections::VecDeque,
    fs::{File, OpenOptions},
    io::{self, Seek, SeekFrom, Write},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::PathBuf,
    ptr::null,
};
use windows_sys::Win32::{
    Storage::FileSystem::{FILE_ATTRIBUTE_TEMPORARY, FILE_FLAG_DELETE_ON_CLOSE},
    System::Memory::*,
};

const ERROR: &str = "长截图条带写入失败，已保留之前的内容";
const LIMIT: &str = "已达到长截图尺寸上限，请先保存当前结果";

#[derive(Default)]
struct Source {
    tail: usize,
    data: Vec<u8>,
    file: Option<File>,
}
impl Source {
    fn append(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let offset = self.tail;
        if self.file.is_none() && offset + bytes.len() > 16 * 1024 * 1024 {
            let name = std::env::temp_dir().join(format!(
                "Highlighter-Native-roll-{}.tmp",
                crate::ai::transcript::new_id()
            ));
            let mut file = OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .share_mode(0)
                .attributes(FILE_ATTRIBUTE_TEMPORARY)
                .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
                .open(name)?;
            file.write_all(&self.data)?;
            self.file = Some(file);
            self.data = Vec::new();
        }
        if let Some(file) = self.file.as_mut() {
            file.seek(SeekFrom::Start(offset as u64))?;
            file.write_all(bytes)?;
        } else {
            self.data
                .try_reserve(bytes.len())
                .map_err(io::Error::other)?;
            self.data.extend_from_slice(bytes);
        }
        self.tail += bytes.len();
        Ok(offset)
    }

    fn read<T>(&self, f: impl FnOnce(&[u8]) -> T) -> Result<T, &'static str> {
        let Some(file) = &self.file else {
            return Ok(f(&self.data));
        };
        struct View(MEMORY_MAPPED_VIEW_ADDRESS);
        impl Drop for View {
            fn drop(&mut self) {
                unsafe {
                    UnmapViewOfFile(self.0);
                }
            }
        }
        // The same worker owns the only file handle and cannot append while
        // the borrowed read-only view is in use.
        unsafe {
            let mapping =
                CreateFileMappingW(file.as_raw_handle(), null(), PAGE_READONLY, 0, 0, null());
            if mapping.is_null() {
                return Err("无法读取长截图条带");
            }
            let address = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, self.tail);
            CloseHandle(mapping);
            if address.Value.is_null() {
                return Err("无法读取长截图条带");
            }
            let view = View(address);
            Ok(f(std::slice::from_raw_parts(
                view.0.Value.cast::<u8>(),
                self.tail,
            )))
        }
    }
}

struct Strip {
    offset: usize,
    length: usize,
    // The preview stores uniformly sampled cross-sections for both axes.
    thumb: Vec<u8>,
}

#[derive(Default)]
pub(super) struct Roll {
    source: Source,
    strips: VecDeque<Strip>,
    horizontal: bool,
    length: usize,
    cross: usize,
    trim: [usize; 2],
    thumb_rows: usize,
}

fn archive_requested(skip_history: bool, global: impl FnOnce() -> bool) -> bool {
    !skip_history && global()
}
impl Roll {
    pub(super) fn len(&self) -> usize {
        self.length
    }
    pub(super) fn count(&self) -> usize {
        self.strips.len()
    }
    pub(super) fn size(&self) -> (usize, usize) {
        let length = self.length - self.trim[0] - self.trim[1];
        if self.horizontal {
            (length, self.cross)
        } else {
            (self.cross, length)
        }
    }
    pub(super) fn margins(&self) -> [usize; 2] {
        self.trim
    }

    // Prepending changes display order only. The newest strip always owns
    // the tail of the byte stream, including after a spill to disk.
    pub(super) fn undo(&mut self, prepend: bool, trim: [usize; 2]) -> Result<(), &'static str> {
        const INVALID: &str = "撤回失败，已保留当前拼接";
        let strip = if prepend {
            self.strips.front()
        } else {
            self.strips.back()
        }
        .ok_or(INVALID)?;
        let previous_len = self.length - strip.length;
        if self.count() < 2
            || trim[0].saturating_add(trim[1]) >= previous_len
            || strip.offset + strip.length * self.cross * 4 != self.source.tail
        {
            return Err(INVALID);
        }
        let rows = strip.thumb.len() / (self.cross.min(384) * 4);
        if let Some(file) = &self.source.file {
            file.set_len(strip.offset as u64).map_err(|_| INVALID)?;
        } else {
            self.source.data.truncate(strip.offset);
        }
        self.source.tail = strip.offset;
        self.length = previous_len;
        self.thumb_rows -= rows;
        self.trim = trim;
        if prepend {
            self.strips.pop_front();
        } else {
            self.strips.pop_back();
        }
        Ok(())
    }

    pub(super) fn trim(&mut self, values: [usize; 2]) -> Result<(), &'static str> {
        if values[0].saturating_add(values[1]) >= self.length {
            return Err("裁剪范围必须保留至少 1 像素");
        }
        self.trim = values;
        Ok(())
    }
    pub(super) fn extend(
        &mut self,
        w: usize,
        h: usize,
        pixels: &[u8],
        horizontal: bool,
        range: std::ops::Range<usize>,
        prepend: bool,
    ) -> Result<(), &'static str> {
        let (along, cross) = if horizontal { (w, h) } else { (h, w) };
        let length = range.len();
        if length == 0
            || range.end > along
            || w * h * 4 != pixels.len()
            || (self.length != 0 && (self.cross != cross || self.horizontal != horizontal))
        {
            return Err("采集尺寸已变化，请重新开启长截图");
        }
        if (self.length + length).max(cross) > 200_000
            || (self.length + length) * cross > 200_000_000
            || self.strips.len() >= 4096
        {
            return Err(LIMIT);
        }
        let mut buffer = Vec::new();
        let bytes = if horizontal {
            buffer
                .try_reserve_exact(length * h * 4)
                .map_err(|_| ERROR)?;
            for row in pixels.chunks_exact(w * 4) {
                buffer.extend_from_slice(&row[range.start * 4..range.end * 4]);
            }
            &buffer[..]
        } else {
            &pixels[range.start * w * 4..range.end * w * 4]
        };
        let thumb_width = cross.min(384);
        let rows = length.min(384);
        let mut thumb = Vec::with_capacity(thumb_width * rows * 4);
        for a in 0..rows {
            let x = a * length / rows;
            for c in 0..thumb_width {
                let y = c * cross / thumb_width;
                let o = if horizontal {
                    y * length + x
                } else {
                    x * cross + y
                } * 4;
                thumb.extend_from_slice(&bytes[o..o + 4]);
            }
        }
        let offset = self.source.append(bytes).map_err(|_| ERROR)?;
        let strip = Strip {
            offset,
            length,
            thumb,
        };
        if prepend {
            self.strips.push_front(strip)
        } else {
            self.strips.push_back(strip)
        }
        self.cross = cross;
        self.horizontal = horizontal;
        self.length += length;
        self.thumb_rows += rows;
        // Do not keep an unbounded second representation of a tall page.
        if self.thumb_rows > 8192 {
            self.thumb_rows = 0;
            let pitch = thumb_width * 4;
            for s in &mut self.strips {
                let rows = s.thumb.len() / pitch;
                if rows > 1 {
                    let mut smaller = Vec::with_capacity(rows.div_ceil(2) * pitch);
                    for line in s.thumb.chunks_exact(pitch).step_by(2) {
                        smaller.extend_from_slice(line);
                    }
                    s.thumb = smaller;
                }
                self.thumb_rows += s.thumb.len() / pitch;
            }
        }
        Ok(())
    }

    // Each range is relative to one physical strip. Applying the trim here
    // keeps the preview and all three output paths on the same pixel edges.
    fn slices(&self) -> impl Iterator<Item = (&Strip, usize, usize)> {
        let mut cursor = 0;
        self.strips.iter().filter_map(move |s| {
            let begin = self.trim[0].saturating_sub(cursor);
            let end = (self.length - self.trim[1])
                .saturating_sub(cursor)
                .min(s.length);
            cursor += s.length;
            (end > begin).then_some((s, begin, end))
        })
    }
    pub(super) fn preview(&self) -> Preview {
        let (w, h) = self.size();
        let factor = (384.0 / w as f64).min(260.0 / h as f64).min(1.);
        let width = ((w as f64 * factor).round() as usize).max(1);
        let height = ((h as f64 * factor).round() as usize).max(1);
        let mut bgra = vec![0; width * height * 4];
        let (along, cross, total) = if self.horizontal {
            (width, height, w)
        } else {
            (height, width, h)
        };
        let pitch = self.cross.min(384);
        let mut cursor = 0;
        let mut line = 0;
        for (s, begin, end) in self.slices() {
            let rows = s.thumb.len() / (pitch * 4);
            while line < along && line * total / along < cursor + end - begin {
                let local = line * total / along - cursor + begin;
                let row = (local * rows / s.length) * pitch;
                for c in 0..cross {
                    let src = (row + c * pitch / cross) * 4;
                    let dst = if self.horizontal {
                        c * width + line
                    } else {
                        line * width + c
                    } * 4;
                    bgra[dst..dst + 4].copy_from_slice(&s.thumb[src..src + 4]);
                }
                line += 1;
            }
            cursor += end - begin;
        }
        Preview {
            width: width as i32,
            height: height as i32,
            bgra,
        }
    }

    fn rows(&self, bytes: &[u8], mut send: impl FnMut(&[u8]) -> io::Result<()>) -> io::Result<()> {
        let (w, h) = self.size();
        if self.horizontal {
            let slices: Vec<_> = self.slices().collect();
            let mut row = Vec::with_capacity(w * 4);
            for y in 0..h {
                row.clear();
                for &(s, begin, end) in &slices {
                    let base = s.offset + y * s.length * 4;
                    row.extend_from_slice(&bytes[base + begin * 4..base + end * 4]);
                }
                send(&row)?;
            }
        } else {
            for (s, begin, end) in self.slices() {
                for row in
                    bytes[s.offset + begin * w * 4..s.offset + end * w * 4].chunks_exact(w * 4)
                {
                    send(row)?;
                }
            }
        }
        Ok(())
    }
    pub(super) fn pixels(&self) -> Result<Vec<u8>, &'static str> {
        let (w, h) = self.size();
        if !copyable(w, h) {
            return Err("超过输出上限，请保存为文件");
        }
        let mut out = Vec::new();
        out.try_reserve_exact(w * h * 4)
            .map_err(|_| "内存不足，请保存为文件")?;
        self.source
            .read(|bytes| {
                self.rows(bytes, |row| {
                    out.extend_from_slice(row);
                    Ok(())
                })
            })?
            .map_err(|_| ERROR)?;
        Ok(out)
    }

    fn encode(
        &self,
        bytes: &[u8],
        output: io::BufWriter<&File>,
        mut thumb: Option<&mut gallery::ThumbnailBuilder>,
    ) -> io::Result<()> {
        let (w, h) = self.size();
        let mut encoder = png::Encoder::new(output, w as u32, h as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().map_err(io::Error::other)?;
        let mut stream = writer.stream_writer().map_err(io::Error::other)?;
        let mut rgb = Vec::with_capacity(w * 3);
        self.rows(bytes, |row| {
            if let Some(builder) = thumb.as_mut() {
                // An optional thumbnail cannot veto the user's export.
                let _ = builder.push_bgra(row, false);
            }
            rgb.clear();
            for p in row.as_chunks::<4>().0 {
                rgb.extend_from_slice(&[p[2], p[1], p[0]]);
            }
            stream.write_all(&rgb)
        })?;
        stream.finish().map_err(io::Error::other)?;
        writer.finish().map_err(io::Error::other)
    }

    pub(super) fn save(
        &self,
        path: Option<PathBuf>,
        skip_history: bool,
    ) -> Result<Option<&'static str>, &'static str> {
        let (w, h) = self.size();
        if w == 0 || h == 0 {
            return Err("没有可保存的画面");
        }
        self.source.read(|bytes| {
            // Use the exact trimmed scanlines during the first encode. The
            // live stitch preview has already discarded most of the detail.
            let history = archive_requested(skip_history, gallery::enabled);
            let mut thumbnail =
                (history && w * h <= 33_554_432).then(|| gallery::ThumbnailBuilder::new(w, h));
            let reuse = thumbnail.is_some();
            let encode_export =
                |output: io::BufWriter<&File>| self.encode(bytes, output, thumbnail.as_mut());
            let saved = match path {
                Some(path) => {
                    export::file::write_to(path, encode_export)?;
                    None
                }
                None => save::write_new_png(&export::directory()?, true, reuse, encode_export)?.1,
            };
            if !history {
                return Ok(None);
            }
            let small = thumbnail.and_then(gallery::ThumbnailBuilder::finish);
            Ok(gallery::long_saved(w, h, small, saved, |output| {
                self.encode(bytes, output, None)
            }))
        })?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_capture_can_only_restrict_history() {
        assert!(archive_requested(false, || true));
        assert!(!archive_requested(false, || false));
        assert!(!archive_requested(true, || panic!(
            "skip must not read preferences"
        )));
    }

    #[test]
    fn history_uses_trimmed_strips_on_both_axes() {
        for horizontal in [false, true] {
            let mut roll = Roll::default();
            let (w, h) = if horizontal { (282, 2) } else { (2, 162) };
            let length = w.max(h);
            let mut pixels = [0, 0, 0, 255].repeat(w * h);
            for (i, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let pos = if horizontal { i % w } else { i / w };
                if pos % 2 == 0 {
                    pixel[0] = 200;
                }
            }
            for _ in 0..2 {
                roll.extend(w, h, &pixels, horizontal, 0..length, false)
                    .unwrap();
            }
            roll.trim([2, 2]).unwrap();
            let (width, height) = roll.size();
            let mut builder = gallery::ThumbnailBuilder::new(width, height);
            roll.rows(&roll.source.data, |row| {
                builder.push_bgra(row, false).unwrap();
                Ok(())
            })
            .unwrap();
            let thumb = builder.finish().unwrap();
            let count = if horizontal { 280 } else { 160 };
            assert_eq!(&thumb[8..], [100, 0, 0, 255].repeat(count));
        }
    }
}

#[cfg(test)]
mod export_tests {
    use super::*;

    #[test]
    fn quick_long_png_archives_the_same_stream_without_reencoding() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(format!(".tmp-long-quick-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        for horizontal in [false, true] {
            let mut roll = Roll::default();
            let (w, h) = (128, 240);
            let pixels: Vec<_> = (0..w * h)
                .flat_map(|i| [i as u8, (i / 128) as u8, 5, 255])
                .collect();
            let length = if horizontal { w } else { h };
            roll.extend(w, h, &pixels, horizontal, 0..length, false)
                .unwrap();
            roll.extend(w, h, &pixels, horizontal, 0..62, true).unwrap();
            roll.trim([7, 11]).unwrap();
            let (width, height) = roll.size();
            let mut small = gallery::ThumbnailBuilder::new(width, height);
            let (path, saved) = save::sample_png(&root, true, |out| {
                roll.encode(&roll.source.data, out, Some(&mut small))
            })
            .unwrap();
            assert!(File::open(&path).is_err());
            let history = root.join("history.png");
            let mut encoded_again = false;
            {
                let out = File::create_new(&history).unwrap();
                gallery::archive_stream(saved, io::BufWriter::new(&out), |_| {
                    encoded_again = true;
                    Ok(())
                })
                .unwrap();
            }
            assert!(!encoded_again);
            assert_eq!(
                std::fs::read(&path).unwrap(),
                std::fs::read(&history).unwrap()
            );
            let mut png = png::Decoder::new(io::BufReader::new(File::open(&history).unwrap()))
                .read_info()
                .unwrap();
            let mut data = vec![0u8; width * height * 3];
            png.next_frame(&mut data).unwrap();
            drop(png);
            let reference = roll.pixels().unwrap();
            let (bgra, src_tail) = reference.as_chunks::<4>();
            let (rgb, dst_tail) = data.as_chunks::<3>();
            assert!(src_tail.is_empty() && dst_tail.is_empty());
            assert_eq!(bgra.len(), rgb.len());
            assert!(
                bgra.iter()
                    .zip(rgb)
                    .all(|(src, dst)| [src[2], src[1], src[0]] == *dst)
            );
            assert!(small.finish().is_some());
            std::fs::remove_file(&path).unwrap();
            std::fs::remove_file(&history).unwrap();
        }
        std::fs::remove_dir(&root).unwrap();
    }
}

#[test]
fn undo_rewinds_an_exclusive_spill_without_corrupting_the_next_append() {
    let mut roll = Roll::default();
    let pixels = vec![73; 2048 * 2048 * 4];
    roll.extend(2048, 2048, &pixels, false, 0..2048, false)
        .unwrap();
    assert!(roll.source.file.is_none());
    let extra = vec![154; 2048 * 6 * 4];
    roll.extend(2048, 6, &extra, false, 0..6, true).unwrap();
    assert!(roll.source.file.is_some());
    assert!(roll.undo(false, [0, 0]).is_err());
    assert_eq!(roll.len(), 2054);
    roll.undo(true, [0, 0]).unwrap();
    assert_eq!(roll.source.tail, pixels.len());
    assert_eq!(
        roll.source.file.as_ref().unwrap().metadata().unwrap().len(),
        pixels.len() as u64
    );
    assert_eq!(roll.pixels().unwrap(), pixels);
    roll.extend(2048, 6, &extra, false, 0..2, false).unwrap();
    let output = roll.pixels().unwrap();
    assert_eq!(&output[..pixels.len()], &pixels);
    assert_eq!(&output[pixels.len()..], &extra[..2048 * 2 * 4]);
}
