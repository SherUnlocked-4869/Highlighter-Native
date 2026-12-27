//! Bounded, local table extraction. The workbook uses inline strings so
//! leading zeroes, long IDs and formula-like text are always preserved as text.
mod preview;
mod review;
mod selection;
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

pub struct Workbook(std::sync::Arc<Table>);

/// The dialog binds the requested range to the exact immutable OCR result.
/// An unavailable selection never means "export everything".
pub struct SaveTarget {
    path: PathBuf,
    source: std::sync::Weak<Table>,
    selection: Option<selection::Rect>,
}

impl SaveTarget {
    pub fn file_name(&self) -> Option<&std::ffi::OsStr> {
        self.path.file_name()
    }
}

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
                top: top as f32,
                bottom: bottom as f32,
                mid: (top + bottom) as f32 * 0.5,
                height: (bottom - top) as f32,
                text: block.text,
            });
        }
        let mut table = grid(cells)?;
        table.review.sample(w, h, pixels, bottom_up, cancel);
        if cancel.load(Ordering::Acquire) {
            return Err("表格识别已取消");
        }
        Ok(Self(std::sync::Arc::new(table)))
    }
    pub fn preview(&self, hwnd: HWND, private: bool) -> Result<Option<SaveTarget>> {
        preview::open(hwnd, self.0.clone(), private)
    }
    fn encode(&self, target: &SaveTarget) -> Result<Vec<u8>> {
        if !target.source.ptr_eq(&std::sync::Arc::downgrade(&self.0)) {
            return Err("请返回原窗口重新识别表格");
        }
        Ok(match target.selection {
            Some(rect) => xlsx::encode(&self.0.selected_table(rect)?),
            None => xlsx::encode(&self.0),
        })
    }
    pub fn save(self, target: SaveTarget) -> Result<()> {
        use std::io::Write;
        let bytes = self.encode(&target)?;
        file::write_to(target.path, |mut out| {
            out.write_all(&bytes)?;
            out.flush()
        })
    }
}

struct Cell {
    x: f32,
    end: f32,
    top: f32,
    bottom: f32,
    mid: f32,
    height: f32,
    text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Merge {
    row: usize,
    col: usize,
    row_span: usize,
    col_span: usize,
}

struct Table {
    columns: usize,
    rows: Vec<Vec<(usize, String)>>,
    merges: Vec<Merge>,
    review: review::Review,
}

struct Entry {
    col: usize,
    end_col: usize,
    text: String,
    bounds: [u32; 4],
    joined: bool,
}

fn grid(mut cells: Vec<Cell>) -> Result<Table> {
    if cells.len() < 4 {
        return Err(NONE);
    }
    cells.sort_unstable_by(|a, b| a.height.total_cmp(&b.height));
    let unit = cells[cells.len() / 2].height.max(3.);
    // Cluster normal-height cells into rows first; tall cells join the row
    // whose vertical range overlaps them the most and may span several rows.
    let mut normal = Vec::new();
    let mut tall = Vec::new();
    for cell in cells {
        if cell.height > unit * 1.7 {
            tall.push(cell);
        } else {
            normal.push(cell);
        }
    }
    if normal.is_empty() {
        normal = tall.split_off(0);
    }
    normal.sort_unstable_by(|a, b| a.mid.total_cmp(&b.mid));
    let mut lines: Vec<Vec<Cell>> = Vec::new();
    for cell in normal {
        if lines
            .last()
            .is_none_or(|line| cell.mid - line[0].mid > unit * 0.6)
        {
            lines.push(Vec::new());
        }
        lines.last_mut().unwrap().push(cell);
    }
    for cell in tall {
        let best = lines
            .iter()
            .enumerate()
            .map(|(index, line)| {
                let line_top = line.iter().map(|c| c.top).fold(f32::MAX, f32::min);
                let line_bottom = line.iter().map(|c| c.bottom).fold(f32::MIN, f32::max);
                let shared = line_bottom.min(cell.bottom) - line_top.max(cell.top);
                (shared, index)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0).then_with(|| b.1.cmp(&a.1)))
            .map(|(_, index)| index)
            .unwrap_or(0);
        if let Some(line) = lines.get_mut(best) {
            line.push(cell);
        } else {
            lines.push(vec![cell]);
        }
    }
    if lines.len() < 2 {
        return Err(NONE);
    }
    if lines.len() > 2048 {
        return Err(LIMIT);
    }
    lines.sort_by(|a, b| {
        let mut mids_a: Vec<f32> = a.iter().map(|cell| cell.mid).collect();
        mids_a.sort_by(|x, y| x.total_cmp(y));
        let mut mids_b: Vec<f32> = b.iter().map(|cell| cell.mid).collect();
        mids_b.sort_by(|x, y| x.total_cmp(y));
        mids_a[mids_a.len() / 2].total_cmp(&mids_b[mids_b.len() / 2])
    });
    // Repeated gaps identify shared column cuts even with centered headings,
    // right-aligned numbers and empty cells.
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
    let columns = cuts.len() + 1;
    let row_centers: Vec<f32> = lines
        .iter()
        .map(|line| {
            let normal: Vec<&Cell> = line
                .iter()
                .filter(|cell| cell.height <= unit * 1.7)
                .collect();
            let cells: Vec<&Cell> = if normal.is_empty() {
                line.iter().collect()
            } else {
                normal
            };
            cells.iter().map(|cell| cell.mid).sum::<f32>() / cells.len().max(1) as f32
        })
        .collect();
    let mut raw_rows = Vec::with_capacity(lines.len());
    for line in lines {
        let mut row: Vec<Entry> = Vec::new();
        let mut right = 0.;
        for word in line {
            let col = cuts
                .partition_point(|&x| x < word.x)
                .min(columns.saturating_sub(1));
            let edge = word.end - unit * 0.1;
            let end_col = (cuts.partition_point(|&x| x < edge) + 1).clamp(col + 1, columns);
            if let Some(last) = row.last_mut()
                && last.col == col
            {
                last.end_col = last.end_col.max(end_col);
                if word.x - right > 0.2 * unit
                    || (last.text.ends_with(|c: char| c.is_ascii_alphanumeric())
                        && word.text.starts_with(|c: char| c.is_ascii_alphanumeric()))
                {
                    last.text.push(' ');
                }
                last.text.push_str(&word.text);
                if last.text.len() > 32767 {
                    return Err(LIMIT);
                }
                last.bounds[1] = last.bounds[1].min(word.top as u32);
                last.bounds[2] = last.bounds[2].max(word.end as u32);
                last.bounds[3] = last.bounds[3].max(word.bottom as u32);
                last.joined = true;
            } else {
                row.push(Entry {
                    col,
                    end_col,
                    text: word.text,
                    bounds: [
                        word.x as u32,
                        word.top as u32,
                        word.end as u32,
                        word.bottom as u32,
                    ],
                    joined: false,
                });
            }
            right = word.end;
        }
        raw_rows.push(row);
    }
    if raw_rows.iter().filter(|r| r.len() >= 2).count() < 2 {
        return Err(NONE);
    }
    let mut merges = Vec::new();
    for (row, entries) in raw_rows.iter().enumerate() {
        for entry in entries {
            let col_span = entry.end_col - entry.col;
            let [_, top, _, bottom] = entry.bounds;
            let mut row_span = 1;
            if (bottom - top) as f32 > unit * 1.7 {
                for &center in row_centers.iter().skip(row + 1) {
                    if center >= top as f32 && center <= bottom as f32 + unit * 0.2 {
                        row_span += 1;
                    } else {
                        break;
                    }
                }
            }
            if col_span > 1 || row_span > 1 {
                merges.push(Merge {
                    row,
                    col: entry.col,
                    row_span,
                    col_span,
                });
            }
        }
    }
    // A guessed span can only join empty coordinates. Never discard an OCR
    // entry to make a guessed span appear valid.
    let review = review::validate(&raw_rows, columns, &mut merges);
    let rows = raw_rows
        .into_iter()
        .map(|entries| entries.into_iter().map(|e| (e.col, e.text)).collect())
        .collect();
    Ok(Table {
        columns,
        rows,
        merges,
        review,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn cell(text: &str, left: f32, top: f32, right: f32, bottom: f32) -> Cell {
        Cell {
            x: left,
            end: right,
            top,
            bottom,
            mid: (top + bottom) * 0.5,
            height: bottom - top,
            text: text.to_owned(),
        }
    }

    #[test]
    fn grid_detects_plain_columns_and_merged_cells() {
        let plain = vec![
            cell("A", 10., 10., 90., 30.),
            cell("B", 210., 10., 290., 30.),
            cell("1", 10., 50., 90., 70.),
            cell("2", 210., 50., 290., 70.),
        ];
        let table = grid(plain).unwrap();
        assert_eq!(table.rows.len(), 2);
        assert_eq!(
            table.rows[0],
            vec![(0, "A".to_owned()), (1, "B".to_owned())]
        );
        assert_eq!(
            table.rows[1],
            vec![(0, "1".to_owned()), (1, "2".to_owned())]
        );
        assert!(table.merges.is_empty());

        let merged_header = vec![
            cell("Title", 100., 10., 200., 30.),
            cell("A", 10., 50., 80., 70.),
            cell("B", 220., 50., 290., 70.),
            cell("C", 10., 90., 80., 110.),
            cell("D", 220., 90., 290., 110.),
        ];
        let table = grid(merged_header).unwrap();
        assert_eq!(table.rows[0], vec![(0, "Title".to_owned())]);
        assert!(table.merges.contains(&Merge {
            row: 0,
            col: 0,
            row_span: 1,
            col_span: 2,
        }));
        let encoded = xlsx::encode(&table);
        let xml = String::from_utf8_lossy(&encoded);
        assert!(xml.contains(r#"<mergeCells count="1"><mergeCell ref="A1:B1"/></mergeCells>"#));
        let merged_rows = vec![
            cell("Tall", 10., 0., 80., 90.),
            cell("A", 220., 10., 290., 25.),
            cell("B", 220., 55., 290., 70.),
            cell("C", 10., 110., 80., 125.),
            cell("D", 220., 110., 290., 125.),
        ];
        let table = grid(merged_rows).unwrap();
        assert_eq!(table.rows.len(), 3);
        assert!(table.merges.contains(&Merge {
            row: 0,
            col: 0,
            row_span: 2,
            col_span: 1,
        }));
    }
}
