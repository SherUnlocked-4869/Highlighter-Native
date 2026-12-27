//! The document list stays frozen while the user arranges this export copy.
use super::*;
use gallery::storyboard::{Problem, Sheet};
use platform_win::{locale::pick, tr_format};
use std::sync::atomic::{AtomicBool, Ordering};

mod panel;

struct Row {
    item: Item,
    field: Field,
    text: String,
}

struct Rendered {
    plan: Arc<Sheet>,
    image: Tile,
}

pub(super) struct Review {
    ticket: Arc<()>,
    rows: Vec<Row>,
    columns: usize,
    numbered: bool,
    invalid: Option<usize>,
    worker: Option<Arc<AtomicBool>>,
    preview: Option<Rendered>,
    detail: Option<usize>,
}

#[derive(Clone, Copy)]
enum Step {
    Up(usize),
    Down(usize),
    Remove(usize),
    Columns(usize),
    Numbers,
    Retry,
}

fn rearrange<T>(rows: &mut Vec<T>, op: Step) {
    match op {
        Step::Up(i) if (1..rows.len()).contains(&i) => rows.swap(i, i - 1),
        Step::Down(i) if i < rows.len().saturating_sub(1) => rows.swap(i, i + 1),
        Step::Remove(i) if rows.len() > 1 && i < rows.len() => {
            rows.remove(i);
        }
        _ => {}
    }
}

impl Review {
    fn reset(&mut self, cx: &mut App) {
        self.ticket = Arc::new(());
        if let Some(job) = &self.worker {
            job.store(true, Ordering::Release);
        }
        if let Some(p) = self.preview.take() {
            cx.drop_image(p.image, None);
        }
        self.detail = None;
        self.invalid = None;
    }
}

impl Gallery {
    pub(super) fn open_sheet(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy
            || self.loading
            || self.departing.is_some()
            || self.review_active()
            || !(2..=9).contains(&self.selected.len())
        {
            return;
        }
        let items = self.picked();
        if items.len() != self.selected.len() {
            self.message = "选中的截图已变化，请刷新后重选".into();
            cx.notify();
            return;
        }
        self.thumbs.pause();
        w.focus(&self.focus, cx);
        let mut rows = Vec::with_capacity(items.len());
        for (i, item) in items.into_iter().enumerate() {
            let field = input::field(
                cx,
                w,
                "图片说明",
                "可选说明，最多 40 字",
                i as isize + 1,
                String::new(),
            );
            field.update(cx, |f, _| f.compact = true);
            cx.observe(&field, |this, field, cx| {
                if this.busy || field.read(cx).composing() {
                    return;
                }
                let Some(review) = this.sheet.as_mut() else {
                    return;
                };
                let Some(row) = review.rows.iter_mut().find(|r| r.field == field) else {
                    return;
                };
                let text = field.read(cx).query().chars().take(41).collect::<String>();
                if text != row.text {
                    row.text = text;
                    this.sheet_preview(true, cx);
                }
            })
            .detach();
            rows.push(Row {
                item,
                field,
                text: String::new(),
            });
        }
        self.sheet = Some(Review {
            ticket: Arc::new(()),
            rows,
            columns: 2,
            numbered: true,
            invalid: None,
            worker: None,
            preview: None,
            detail: None,
        });
        self.sheet_preview(false, cx);
    }

    pub(super) fn release_sheet(&mut self, cx: &mut App) {
        if let Some(mut review) = self.sheet.take() {
            review.reset(cx);
        }
    }

    pub(super) fn leave_sheet(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self
            .sheet
            .as_mut()
            .is_some_and(|review| review.detail.take().is_none())
        {
            self.release_sheet(cx);
            self.message.clear();
        }
        w.focus(&self.focus, cx);
        cx.notify();
    }

    fn sheet_step(&mut self, op: Step, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(review) = &mut self.sheet else {
            return;
        };
        match op {
            Step::Columns(n) => review.columns = n,
            Step::Numbers => review.numbered = !review.numbered,
            _ => rearrange(&mut review.rows, op),
        }
        review.columns = review.columns.min(review.rows.len());
        self.sheet_preview(false, cx);
    }

    fn sheet_problem(&mut self, error: Problem, cx: &mut Context<Self>) {
        if let Some(review) = &mut self.sheet {
            if error.index.is_some() {
                review.reset(cx);
                review.invalid = error.index;
            }
            self.message = match error.index {
                Some(i) => tr_format!(
                    "第 {} 格 · {}",
                    "Cell {} · {}",
                    "第 {} 格 · {}",
                    i + 1,
                    tr(error.reason)
                ),
                None => tr(error.reason).into(),
            };
        }
    }

    // Debounce captions and retain only the newest order. A cancelled scan
    // returns its slot before the next raster can be allocated.
    fn sheet_preview(&mut self, debounce: bool, cx: &mut Context<Self>) {
        let Some(review) = &mut self.sheet else {
            return;
        };
        review.reset(cx);
        self.message.clear();
        cx.notify();
        if review.rows.len() < 2 {
            self.message = pick(
                "请至少保留两张截图，返回后可重新选择",
                "Keep at least two screenshots. Go back to select again.",
                "請至少保留兩張截圖，返回後可重新選擇",
            )
            .into();
            return;
        }
        if review.worker.is_some() {
            return;
        }
        let token = Arc::new(AtomicBool::new(false));
        review.worker = Some(token.clone());
        let cells = review
            .rows
            .iter()
            .map(|r| (r.item.clone(), r.text.clone()))
            .collect();
        let (columns, numbered) = (review.columns, review.numbered);
        cx.spawn(async move |this, cx| {
            if debounce {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(320))
                    .await;
            }
            let stop = token.clone();
            let result = cx
                .background_spawn(async move {
                    #[cfg(not(all(test, todo_view_tests)))]
                    let rendered =
                        Sheet::render(cells, columns, numbered, || stop.load(Ordering::Acquire));
                    #[cfg(all(test, todo_view_tests))]
                    let rendered = super::fixture::synthetic_sheet(cells, columns, numbered, &stop);
                    rendered.and_then(|(plan, pixels)| {
                        let (w, h) = plan.size();
                        let data =
                            image::RgbaImage::from_raw(w, h, pixels).ok_or("无法生成拼图预览")?;
                        Ok((plan, data))
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(review) = &mut this.sheet else {
                    return;
                };
                if !review
                    .worker
                    .as_ref()
                    .is_some_and(|t| Arc::ptr_eq(t, &token))
                {
                    return;
                }
                review.worker = None;
                if token.load(Ordering::Acquire) {
                    this.sheet_preview(true, cx);
                    return;
                }
                match result {
                    Ok((plan, data)) => {
                        review.preview = Some(Rendered {
                            plan: Arc::new(plan),
                            image: tile(data),
                        });
                    }
                    Err(error) => this.sheet_problem(error, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn write_sheet(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(review) = &self.sheet else { return };
        let Some(preview) = &review.preview else {
            return;
        };
        if review
            .rows
            .iter()
            .any(|r| r.field.read(cx).composing() || r.field.read(cx).query() != r.text)
        {
            return;
        }
        let Some(owner) = handle(w).map(|p| p as isize) else {
            return;
        };
        let plan = preview.plan.clone();
        let image = preview.image.clone();
        self.busy = true;
        self.message = pick("正在导出拼图…", "Exporting sheet…", "正在匯出拼圖…").into();
        w.focus(&self.focus, cx);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    plan.export(owner, image.as_bytes(0).ok_or("无法读取拼图预览")?)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(true) => {
                        this.release_sheet(cx);
                        this.message =
                            pick("已导出拼图 PNG", "Sheet exported to PNG", "已匯出拼圖 PNG")
                                .into();
                    }
                    Ok(false) => this.message.clear(),
                    Err(error) => this.sheet_problem(error, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(all(test, todo_view_tests))]
impl Review {
    pub(super) fn captions(&self, cx: &App) -> Vec<(String, String, String)> {
        self.rows
            .iter()
            .map(|r| {
                (
                    r.item.id().into(),
                    r.field.read(cx).query().into(),
                    r.text.clone(),
                )
            })
            .collect()
    }

    pub(super) fn test_detail(&self) -> Option<usize> {
        self.detail
    }

    pub(super) fn test_layout(&self) -> (usize, bool) {
        (self.columns, self.numbered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn move_and_remove_preserve_item_caption_pairs_and_the_source_selection() {
        let selected = [(1, "甲"), (2, "乙"), (3, "丙")];
        let mut rows = selected.to_vec();
        for op in [Step::Up(2), Step::Down(0), Step::Up(0), Step::Down(2)] {
            rearrange(&mut rows, op);
        }
        assert_eq!(rows, [(3, "丙"), (1, "甲"), (2, "乙")]);
        for op in [Step::Remove(2), Step::Remove(0), Step::Remove(0)] {
            rearrange(&mut rows, op);
        }
        assert_eq!(rows, [(1, "甲")]);
        assert_eq!(selected, [(1, "甲"), (2, "乙"), (3, "丙")]);
    }
}
