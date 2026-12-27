use super::*;

pub const PDF_VOLUME: usize = 50;
pub const PDF_LIMIT: usize = 500;

#[derive(Debug)]
pub struct PdfFailure {
    pub written: usize,
    pub invalid: Option<usize>,
    pub reason: &'static str,
}

impl PdfFailure {
    fn image(written: usize, index: usize) -> Self {
        Self {
            written,
            invalid: Some(index),
            reason: "有截图已变化、缺失或损坏，请核对页序",
        }
    }
}
impl From<&'static str> for PdfFailure {
    fn from(reason: &'static str) -> Self {
        Self {
            written: 0,
            invalid: None,
            reason,
        }
    }
}

fn validate(count: usize) -> Result<(), &'static str> {
    match count {
        0 => Err("选中的截图文件已不存在"),
        1..=PDF_LIMIT => Ok(()),
        _ => Err("单次最多处理 500 项历史记录"),
    }
}

fn choose_pdf(owner: isize) -> Result<Option<PathBuf>, PdfFailure> {
    let owner = owner as HWND;
    if owner.is_null() || unsafe { GetForegroundWindow() } != owner {
        return Err("请在前台导出截图".into());
    }
    export::file::choose_format(owner, "pdf").map_err(Into::into)
}

impl Item {
    /// Switching back from fit-width must not authorize exporting the old
    /// head if a newer revision appeared while the review was open.
    pub fn export_whole_pdf(&self, owner: isize) -> Result<Option<usize>, PdfFailure> {
        let Some(path) = choose_pdf(owner)? else {
            return Ok(None);
        };
        self.write_whole_pdf(&path).map(Some)
    }

    pub(super) fn write_whole_pdf(&self, path: &Path) -> Result<usize, PdfFailure> {
        let target = export::file::SelectedOutput::capture(path)?;
        let _lock = self.checked_head().map_err(|_| PdfFailure::image(0, 0))?;
        let mut bad = None;
        let result = target.publish(
            |out| {
                let count = export::pdf::history(std::slice::from_ref(self), &mut bad, out)?;
                if count != 1 {
                    bad = Some(0);
                    return Err(io::ErrorKind::InvalidData.into());
                }
                Ok(())
            },
            || {
                self.head_unchanged()
                    .then_some(())
                    .ok_or_else(|| PdfFailure::image(0, 0))
            },
        );
        if bad.is_some() {
            return Err(PdfFailure::image(0, 0));
        }
        result.map(|_| 1)
    }
}

/// The native dialog confirms a single name. For multiple volumes the
/// selected name is a stem; every derived name must be new.
pub fn export_pdf(owner: isize, items: Vec<Item>) -> Result<Option<usize>, PdfFailure> {
    validate(items.len())?;
    let Some(path) = choose_pdf(owner)? else {
        return Ok(None);
    };
    write(&path, &items).map(Some)
}

pub(super) fn write(path: &Path, items: &[Item]) -> Result<usize, PdfFailure> {
    validate(items.len())?;
    let parts = items.len().div_ceil(PDF_VOLUME);
    let mut names = Vec::with_capacity(parts);
    for n in 1..=parts {
        let mut name = path.to_owned();
        if parts > 1 {
            let mut stem = path.file_stem().ok_or("无效的文件名")?.to_os_string();
            stem.push(format!("-{n:02}.pdf"));
            name.set_file_name(stem);
            if name.try_exists().unwrap_or(true) {
                return Err("分卷文件名已存在或不可用，请另选名称".into());
            }
        }
        names.push(name);
    }
    // Do not publish a partial first volume if a later page is already gone.
    if let Some(i) = items.iter().position(|item| item.checked_png().is_err()) {
        return Err(PdfFailure::image(0, i));
    }
    let mut written = 0;
    for (pages, name) in items.chunks(PDF_VOLUME).zip(names) {
        let mut bad = None;
        // Keep only this volume's handles, preventing replacement of any
        // confirmed page while its siblings are being streamed.
        let _locks = pages
            .iter()
            .enumerate()
            .map(|(i, item)| {
                item.checked_png()
                    .map_err(|_| PdfFailure::image(written, written + i))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let result = export::file::publish(name, parts == 1, |out| {
            let count = export::pdf::history(pages, &mut bad, out)?;
            if count != pages.len() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if let Some(i) = pages.iter().position(|item| item.original().is_none()) {
                bad = Some(i);
                return Err(io::ErrorKind::NotFound.into());
            }
            Ok(())
        });
        if let Some(i) = bad {
            return Err(PdfFailure::image(written, written + i));
        }
        result.map_err(|reason| PdfFailure {
            written,
            reason,
            invalid: None,
        })?;
        written += pages.len();
    }
    Ok(written)
}

#[test]
fn bounded_without_truncating() {
    assert!(validate(0).is_err());
    for n in [1, 50, 51, 500] {
        assert!(validate(n).is_ok());
    }
    assert!(validate(501).is_err());
}
