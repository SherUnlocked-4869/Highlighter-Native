//! Bounded, local table extraction. The workbook uses inline strings so
//! leading zeroes, long IDs and formula-like text are always preserved as text.
mod xlsx;
pub(crate) use xlsx::zip;
use crate::surface::export::file;
use std::path::PathBuf;
use windows::{
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
};
use windows_sys::Win32::Foundation::HWND;
type Result<T> = std::result::Result<T, &'static str>;
const NONE: &str = "未识别到至少两行两列的表格";
const LIMIT: &str = "表格过大，请缩小识别范围";
const INVALID: &str = "表格识别失败，原图已保留";

struct Runtime;
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe {
            RoUninitialize();
        }
    }
}

pub struct Workbook(Vec<u8>);
impl Workbook {
    pub fn recognize(w: u32, h: u32, pixels: &[u8], bottom_up: bool) -> Result<Self> {
        let rows = grid(Self::words(w, h, pixels, bottom_up)?)?;
        Ok(Self(xlsx::encode(&rows)))
    }
    pub fn word_boxes(w: u32, h: u32, bgra: &[u8]) -> Result<Vec<[f32; 4]>> {
        Self::words(w, h, bgra, false).map(|cells| {
            cells
                .into_iter()
                .map(|c| [c.x, c.mid - c.height * 0.5, c.end, c.mid + c.height * 0.5])
                .collect()
        })
    }
    fn words(w: u32, h: u32, pixels: &[u8], bottom_up: bool) -> Result<Vec<Cell>> {
        if !crate::settings::enabled(crate::settings::OCR) {
            return Err("请在「通用 → 功能模块」启用文本识别");
        }
        if w == 0
            || h == 0
            || u64::from(w) * u64::from(h) > 9_000_000
            || pixels.len() != w as usize * h as usize * 4
        {
            return Err(LIMIT);
        }
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED).map_err(|_| INVALID)?;
        }
        let _runtime = Runtime;
        if w.max(h) > OcrEngine::MaxImageDimension().map_err(|_| INVALID)? {
            return Err(LIMIT);
        }
        let engine = OcrEngine::TryCreateFromUserProfileLanguages()
            .map_err(|_| "未找到可用的 Windows OCR 语言")?;
        let buffer = DataWriter::new().map_err(|_| INVALID)?;
        let mut row = vec![0; w as usize];
        for y in 0..h {
            let index = if bottom_up { h - y - 1 } else { y } as usize * w as usize * 4;
            for (gray, pixel) in row.iter_mut().zip(pixels[index..].chunks_exact(4)) {
                *gray = ((77 * u32::from(pixel[2])
                    + 150 * u32::from(pixel[1])
                    + 29 * u32::from(pixel[0])
                    + 128)
                    >> 8) as u8;
            }
            buffer.WriteBytes(&row).map_err(|_| INVALID)?;
        }
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
            &buffer.DetachBuffer().map_err(|_| INVALID)?,
            BitmapPixelFormat::Gray8,
            w as i32,
            h as i32,
        )
        .map_err(|_| INVALID)?;
        let result = engine
            .RecognizeAsync(&bitmap)
            .and_then(|op| op.join())
            .map_err(|_| INVALID)?;
        let lines = result.Lines().map_err(|_| INVALID)?;
        let mut cells = Vec::new();
        let mut length = 0;
        for i in 0..lines.Size().map_err(|_| INVALID)? {
            let words = lines
                .GetAt(i)
                .and_then(|l| l.Words())
                .map_err(|_| INVALID)?;
            for j in 0..words.Size().map_err(|_| INVALID)? {
                let word = words.GetAt(j).map_err(|_| INVALID)?;
                let r = word.BoundingRect().map_err(|_| INVALID)?;
                let text = word.Text().map_err(|_| INVALID)?.to_string();
                if text.trim().is_empty() || r.Height <= 0. || r.Width <= 0. {
                    continue;
                }
                length += text.len();
                if length > 262144 || cells.len() >= 12000 {
                    return Err(LIMIT);
                }
                cells.push(Cell {
                    x: r.X,
                    end: r.X + r.Width,
                    mid: r.Y + r.Height * 0.5,
                    height: r.Height,
                    text,
                });
            }
        }
        Ok(cells)
    }
    pub fn choose(hwnd: HWND) -> Result<Option<PathBuf>> {
        file::choose_format(hwnd, "xlsx")
    }
    pub fn save(self, path: PathBuf) -> Result<()> {
        use std::io::Write;
        file::write_to(path, |mut out| {
            out.write_all(&self.0)?;
            out.flush()
        })
    }
}

struct Cell {
    x: f32,
    end: f32,
    mid: f32,
    height: f32,
    text: String,
}
fn grid(mut cells: Vec<Cell>) -> Result<Vec<Vec<(usize, String)>>> {
    if cells.len() < 4 {
        return Err(NONE);
    }
    cells.sort_unstable_by(|a, b| a.height.total_cmp(&b.height));
    let unit = cells[cells.len() / 2].height.max(3.);
    cells.sort_unstable_by(|a, b| a.mid.total_cmp(&b.mid));
    let mut lines: Vec<Vec<Cell>> = Vec::new();
    for cell in cells {
        if lines
            .last()
            .is_none_or(|line| cell.mid - line[0].mid > unit * 0.6)
        {
            lines.push(Vec::new())
        }
        lines.last_mut().unwrap().push(cell);
    }
    if lines.len() < 2 {
        return Err(NONE);
    }
    if lines.len() > 2048 {
        return Err(LIMIT);
    }
    // Cluster visually aligned lines first. Join adjacent words but keep the
    // whitespace between cells. Repeated gaps identify shared column cuts
    // even with centered headings, right-aligned numbers, and empty cells.
    let mut gaps = Vec::new();
    for line in &mut lines {
        line.sort_unstable_by(|a, b| a.x.total_cmp(&b.x));
        for pair in line.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            if b.x - a.end >= unit * 0.85 {
                gaps.push((a.end + unit * 0.2, 1i32));
                gaps.push((b.x - unit * 0.2, -1));
            }
        }
    }
    gaps.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut cuts = Vec::new();
    let (mut count, mut start) = (0, 0.);
    for (x, delta) in gaps {
        count += delta;
        if count == 2 && delta == 1 {
            start = x
        } else if count == 1 && delta == -1 && x - start >= unit * 0.2 {
            let cut = (x + start) * 0.5;
            if cuts.last().is_none_or(|prev: &f32| cut - *prev > unit) {
                cuts.push(cut);
            }
        }
    }
    if cuts.is_empty() {
        return Err(NONE);
    }
    if cuts.len() >= 256 {
        return Err(LIMIT);
    }
    let mut rows = Vec::new();
    for line in lines {
        let mut row: Vec<(usize, String)> = Vec::new();
        let mut right = 0.;
        for word in line {
            let column = cuts.partition_point(|&x| x < word.x);
            if let Some((col, text)) = row.last_mut()
                && *col == column
            {
                if word.x - right > 0.2 * unit
                    || (text.ends_with(|c: char| c.is_ascii_alphanumeric())
                        && word.text.starts_with(|c: char| c.is_ascii_alphanumeric()))
                {
                    text.push(' ');
                }
                text.push_str(&word.text);
                if text.len() > 32767 {
                    return Err(LIMIT);
                }
            } else {
                row.push((column, word.text));
            }
            right = word.end;
        }
        rows.push(row);
    }
    if rows.iter().filter(|r| r.len() >= 2).count() < 2 {
        return Err(NONE);
    }
    Ok(rows)
}
