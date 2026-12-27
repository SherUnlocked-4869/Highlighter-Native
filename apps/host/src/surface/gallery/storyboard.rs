//! A small, flat contact sheet of the exact history revisions picked on entry.
//! The UI keeps the sole full-size raster as its preview through export.
use super::*;

mod caption;
#[cfg(test)]
mod tests;

const GAP: usize = 20;
const LABEL: usize = 44;
const MAX_WIDTH: usize = 2400;
const MAX_HEIGHT: usize = 3000;

#[derive(Debug)]
pub struct Problem {
    pub index: Option<usize>,
    pub reason: &'static str,
}
impl Problem {
    fn cell(index: usize, reason: &'static str) -> Self {
        Self {
            index: Some(index),
            reason,
        }
    }

    fn changed(index: usize) -> Self {
        Self::cell(
            index,
            "截图已变化、缺失或不可用，请移除此格或返回列表重新选择",
        )
    }
}
impl From<&'static str> for Problem {
    fn from(reason: &'static str) -> Self {
        Self {
            index: None,
            reason,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Place {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
    // The slot includes the caption and all surrounding white space.
    pub slot: [usize; 4],
}

pub struct Sheet {
    items: Vec<Item>,
    places: Vec<Place>,
    limits: (u32, u32),
    width: usize,
    height: usize,
}

impl Sheet {
    pub fn size(&self) -> (u32, u32) {
        (self.width as u32, self.height as u32)
    }

    pub fn places(&self) -> &[Place] {
        &self.places
    }

    fn layout(items: Vec<Item>, columns: usize, labelled: bool) -> Result<Self, Problem> {
        if !(2..=9).contains(&items.len()) || !(1..=3).contains(&columns) {
            return Err("请选择 2–9 张不同的截图".into());
        }
        for (i, item) in items.iter().enumerate() {
            if item.damaged || item.width == 0 || item.height == 0 {
                return Err(Problem::changed(i));
            }
            if items[..i]
                .iter()
                .any(|previous| previous.same_document(item))
            {
                return Err(Problem::cell(i, "同一张截图只能加入一次"));
            }
        }
        let columns = columns.min(items.len());
        let rows = items.len().div_ceil(columns);
        let band = if labelled { LABEL } else { 0 };
        let max_width = (MAX_WIDTH - GAP * (columns + 1)) / columns;
        let max_height = (MAX_HEIGHT - GAP * (rows + 1)) / rows - band;
        let sizes: Vec<_> = items
            .iter()
            .map(|item| {
                thumbnail::fit(
                    item.width as usize,
                    item.height as usize,
                    max_width,
                    max_height,
                )
            })
            .collect();
        let slot = sizes
            .iter()
            .map(|&(w, _)| w)
            .max()
            .unwrap()
            .max(if labelled { 640 } else { 1 });
        let width = columns * slot + GAP * (columns + 1);
        let mut height = GAP;
        let mut places = Vec::with_capacity(items.len());
        for row in sizes.chunks(columns) {
            let tallest = row.iter().map(|&(_, h)| h).max().unwrap();
            for (col, &(w, h)) in row.iter().enumerate() {
                let left = GAP + col * (slot + GAP);
                places.push(Place {
                    x: left + (slot - w) / 2,
                    y: height + band + (tallest - h) / 2,
                    width: w,
                    height: h,
                    slot: [left, height, slot, tallest + band],
                });
            }
            height += tallest + band + GAP;
        }
        debug_assert!(width <= MAX_WIDTH && height <= MAX_HEIGHT);
        Ok(Self {
            items,
            places,
            limits: (max_width as u32, max_height as u32),
            width,
            height,
        })
    }

    fn hold(&self) -> Result<Vec<fs::File>, Problem> {
        self.items
            .iter()
            .enumerate()
            .map(|(i, item)| item.checked_head().map_err(|_| Problem::changed(i)))
            .collect()
    }

    fn check(&self) -> Result<(), Problem> {
        if let Some(i) = self.items.iter().position(|item| !item.head_unchanged()) {
            return Err(Problem::changed(i));
        }
        Ok(())
    }

    pub fn render(
        cells: Vec<(Item, String)>,
        columns: usize,
        numbered: bool,
        cancelled: impl Fn() -> bool,
    ) -> Result<(Self, Vec<u8>), Problem> {
        let (items, captions): (Vec<_>, Vec<_>) = cells.into_iter().unzip();
        let labelled = numbered || captions.iter().any(|text| !text.trim().is_empty());
        let sheet = Self::layout(items, columns, labelled)?;
        if cancelled() {
            return Err("已取消拼图".into());
        }
        let _held = sheet.hold()?;
        let bytes = 4 * sheet.width * sheet.height;
        let mut pixels = Vec::new();
        pixels
            .try_reserve_exact(bytes)
            .map_err(|_| "无法分配拼图空间")?;
        pixels.resize(bytes, 255);
        if labelled {
            for (i, place) in sheet.places.iter().enumerate() {
                if cancelled() {
                    return Err("已取消拼图".into());
                }
                let [x, y, width, _] = place.slot;
                caption::paint(
                    &mut pixels[(y * sheet.width + x) * 4..],
                    sheet.width,
                    width,
                    numbered.then_some(i + 1),
                    &captions[i],
                )
                .map_err(|e| Problem::cell(i, e))?;
            }
        }
        // At most one scaled cell and its PNG row scratch area beside the sheet.
        for (i, (item, place)) in sheet.items.iter().zip(&sheet.places).enumerate() {
            let (w, h, tile) = item
                .scaled_png(sheet.limits.0, sheet.limits.1, &cancelled)
                .filter(|(w, h, _)| (*w as usize, *h as usize) == (place.width, place.height))
                .ok_or_else(|| Problem::cell(i, "截图已变化、损坏或格式不支持，请核对这一格"))?;
            debug_assert_eq!(tile.len(), 4 * w as usize * h as usize);
            for (row, src) in tile.chunks_exact(w as usize * 4).enumerate() {
                if cancelled() {
                    return Err("已取消拼图".into());
                }
                let start = ((place.y + row) * sheet.width + place.x) * 4;
                pixels[start..start + src.len()].copy_from_slice(src);
            }
        }
        sheet.check()?;
        Ok((sheet, pixels))
    }

    pub fn export(&self, owner: isize, pixels: &[u8]) -> Result<bool, Problem> {
        let owner = owner as HWND;
        if owner.is_null() || unsafe { GetForegroundWindow() } != owner {
            return Err("请在前台导出截图".into());
        }
        let Some(path) = export::file::choose_format(owner, "png")? else {
            return Ok(false);
        };
        self.write(path, pixels)?;
        Ok(true)
    }

    fn write(&self, path: PathBuf, pixels: &[u8]) -> Result<(), Problem> {
        if managed_name(&path) {
            return Err("不能覆盖截图历史，请改用其他文件名".into());
        }
        if pixels.len() != self.width * self.height * 4 {
            return Err("拼图预览已失效，请重新生成".into());
        }
        let _held = self.hold()?;
        let (w, h) = self.size();
        let mut stale = None;
        // choose_format has obtained explicit overwrite approval for this single path.
        let result = export::file::publish(path, true, |out| {
            save::encode_frame((w, h, pixels), false, true, out)?;
            if let Err(error) = self.check() {
                stale = Some(error);
                return Err(io::ErrorKind::InvalidData.into());
            }
            Ok(())
        });
        if let Some(error) = stale {
            return Err(error);
        }
        result.map_err(Into::into)
    }
}
