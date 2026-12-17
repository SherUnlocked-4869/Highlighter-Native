//! Bounded, local table extraction. The workbook uses inline strings so
//! leading zeroes, long IDs and formula-like text are always preserved as text.
mod xlsx;
use crate::surface::export::file;
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};
use windows_sys::Win32::Foundation::HWND;
pub(crate) use xlsx::zip;
type Result<T> = std::result::Result<T, &'static str>;
const NONE: &str = "未识别到至少两行两列的表格";
const LIMIT: &str = "表格过大，请缩小识别范围";

pub struct Workbook(Vec<u8>);
impl Workbook {
    pub fn recognize(
        w: u32,
        h: u32,
        pixels: &[u8],
        bottom_up: bool,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        let blocks =
            crate::local_ocr::regions_bgra(w, h, pixels, bottom_up, cancel).map_err(|reason| {
                match reason {
                    "文字过多，请缩小识字范围" | "超过本机识别尺寸限制" => {
                        LIMIT
                    }
                    "识字失败，原图已保留" => "表格识别失败，原图已保留",
                    "识别已取消" => "表格识别已取消",
                    other => other,
                }
            })?;
        let mut cells = Vec::with_capacity(blocks.len());
        for block in blocks {
            let Some([left, top, right, bottom]) = block.bounds else {
                continue;
            };
            if block.text.len() > 32767 {
                return Err(LIMIT);
            }
            cells.push(Cell {
                x: left as f32,
                end: right as f32,
                mid: (top + bottom) as f32 * 0.5,
                height: (bottom - top) as f32,
                text: block.text,
            });
        }
        let rows = grid(cells)?;
        if cancel.load(Ordering::Acquire) {
            return Err("表格识别已取消");
        }
        Ok(Self(xlsx::encode(&rows)))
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
