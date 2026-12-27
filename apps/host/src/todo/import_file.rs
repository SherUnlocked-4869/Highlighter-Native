//! Local files produce temporary drafts only. Keep paths, unknown metadata
//! and the original document outside the task model.
use super::{Task, ingress, parse_time, validate};
use platform_win::locale::{pick, tr_error};
use std::{
    collections::HashMap,
    fs::File,
    io::Read,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
};

mod csv;
mod markdown;
#[cfg(test)]
mod tests;

const MAX_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug)]
pub struct Preview {
    pub rows: Vec<Row>,
    pub notice: String,
}

#[derive(Debug)]
pub struct Row {
    pub task: Task,
    /// First physical line of this record, starting at one.
    pub line: usize,
    pub checked: bool,
    pub warning: String,
}

fn too_large() -> String {
    pick(
        "文件超过 4 MiB，请拆分后导入。",
        "Split the file into parts of 4 MiB or less.",
        "檔案超過 4 MiB，請分割後匯入。",
    )
    .into()
}

/// Run on a worker after the file picker returns. Never include the path or
/// raw I/O errors in a message that might be forwarded to the UI.
pub fn read(path: &Path) -> Result<Preview, String> {
    let csv = match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("csv") => true,
        Some("md" | "markdown") => false,
        _ => {
            return Err(pick(
                "请选择 .md、.markdown 或 .csv 文件。",
                "Choose an .md, .markdown or .csv file.",
                "請選擇 .md、.markdown 或 .csv 檔案。",
            )
            .into());
        }
    };
    ingress::local_file(path.to_str().unwrap_or_default()).map_err(tr_error)?;
    let unavailable = |_| tr_error("文件已移动、删除或无法访问");
    let file = File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(unavailable)?;
    let meta = file.metadata().map_err(unavailable)?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(tr_error("仅支持本地磁盘上的普通文件"));
    }
    if meta.len() > MAX_BYTES as u64 {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(unavailable)?;
    if bytes.len() > MAX_BYTES {
        return Err(too_large());
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| encoding_error())?;
    parse(text, csv)
}

fn encoding_error() -> String {
    pick(
        "请将文件另存为 UTF-8 文本后再导入。",
        "Save the file as UTF-8 text and try again.",
        "請將檔案另存為 UTF-8 文字後再匯入。",
    )
    .into()
}

pub fn parse(text: &str, csv: bool) -> Result<Preview, String> {
    if text.len() > MAX_BYTES {
        return Err(too_large());
    }
    if text.contains('\0') {
        return Err(encoding_error());
    }
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let normalized;
    let text = if text.contains('\r') {
        normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        normalized.as_str()
    } else {
        text
    };
    let mut p = if csv {
        csv::parse(text)?
    } else {
        markdown::parse(text)?
    };
    if p.rows.is_empty() {
        return Err(if csv {
            pick(
                "表头后没有待办记录。",
                "No tasks after the header.",
                "標題列後沒有待辦記錄。",
            )
        } else {
            pick(
                "未找到 - [ ] 或 - [x] 任务。",
                "No - [ ] or - [x] tasks found.",
                "找不到 - [ ] 或 - [x] 任務。",
            )
        }
        .into());
    }
    let mut counts = HashMap::new();
    for r in &p.rows {
        *counts.entry(r.task.title.clone()).or_insert(0) += 1;
    }
    for row in &mut p.rows {
        if !row.task.title.is_empty() && counts[&row.task.title] > 1 {
            row.warn(pick(
                "文件内有同名项",
                "Duplicate title in file",
                "檔案內有同名項",
            ));
        }
    }
    Ok(p)
}

fn at(line: usize, message: &str) -> String {
    platform_win::tr_format!(
        "第 {line} 行 · {message}",
        "Line {line} · {message}",
        "第 {line} 行 · {message}"
    )
}

impl Preview {
    fn add(
        &mut self,
        line: usize,
        title: &str,
        notes: &str,
        due: &str,
    ) -> Result<&mut Row, String> {
        if self.rows.len() == validate::LIMIT {
            return Err(at(
                line,
                pick(
                    "每批最多 500 项，请拆分文件。",
                    "Split into batches of up to 500 tasks.",
                    "每批最多 500 項，請分割檔案。",
                ),
            ));
        }
        if notes.chars().count() > 65_536 {
            return Err(at(
                line,
                pick(
                    "备注超过 65,536 字。",
                    "Notes exceed 65,536 characters.",
                    "備註超過 65,536 字。",
                ),
            ));
        }
        let title = title.trim();
        // Small mistakes stay editable. A megabyte-sized single-line text
        // field must never reach the review window's text layout.
        if title.chars().count() > 4096 {
            return Err(at(
                line,
                pick(
                    "标题超过 4,096 字，请先缩短。",
                    "Shorten titles over 4,096 characters.",
                    "標題超過 4,096 字，請先縮短。",
                ),
            ));
        }
        let mut row = Row {
            line,
            checked: true,
            warning: String::new(),
            task: Task {
                id: self.rows.len() as u64 + 1,
                title: title.replace(char::is_control, " "),
                notes: notes.into(),
                ..Task::default()
            },
        };
        if title != row.task.title {
            row.exclude(pick(
                "标题控制字符已换为空格",
                "Title controls replaced with spaces",
                "標題控制字元已換為空格",
            ));
        }
        if !validate::single(&row.task.title, validate::TITLE) {
            row.exclude(pick(
                "标题须为 1–180 字单行文字",
                "Title must be 1–180 characters on one line",
                "標題須為 1–180 字單行文字",
            ));
        }
        match parse_time(due, true) {
            Ok(value) => row.task.due = value,
            Err(_) => row.exclude(pick(
                "截止无效，已留空",
                "Invalid due date left blank",
                "截止無效，已留空",
            )),
        }
        self.rows.push(row);
        Ok(self.rows.last_mut().unwrap())
    }
}

impl Row {
    fn warn(&mut self, message: &str) {
        if !self.warning.is_empty() {
            self.warning.push_str(" · ");
        }
        self.warning.push_str(message);
    }

    fn exclude(&mut self, message: &str) {
        self.checked = false;
        self.warn(message);
    }

    fn closed(&mut self, skipped: bool) {
        self.exclude(if skipped {
            pick(
                "已跳过，勾选将新建未完成项",
                "Skipped. Select to create an open task.",
                "已略過，勾選將新增未完成項",
            )
        } else {
            pick(
                "已完成，勾选将新建未完成项",
                "Completed. Select to create an open task.",
                "已完成，勾選將新增未完成項",
            )
        });
    }
}

#[derive(PartialEq)]
enum State {
    Open,
    Done,
    Skipped,
}

fn state(s: &str) -> Option<State> {
    match s.trim().to_ascii_lowercase().as_str() {
        "已跳过" | "已略過" | "已跳過" | "skipped" => Some(State::Skipped),
        "已完成" | "逾期完成" | "completed" | "completed late" | "done" => Some(State::Done),
        "可做"
        | "可開始"
        | "ready"
        | "已逾期"
        | "overdue"
        | "已逾期，仍在等待"
        | "overdue and waiting"
        | "等待前置"
        | "等待前置任務"
        | "waiting on tasks"
        | "未到可做时间"
        | "未到可做時間"
        | "not yet available"
        | "未完成"
        | "open" => Some(State::Open),
        _ => None,
    }
}
