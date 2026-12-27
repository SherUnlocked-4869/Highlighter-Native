use super::*;

// Parse one record at a time. Newlines inside quotes are data and still
// advance the physical line number reported for subsequent records.
struct Records<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
    line: usize,
}

impl Records<'_> {
    fn next(&mut self) -> Result<Option<(usize, Vec<String>)>, String> {
        while self.chars.next_if_eq(&'\n').is_some() {
            self.line += 1;
        }
        if self.chars.peek().is_none() {
            return Ok(None);
        }
        let line = self.line;
        let quotes = || {
            at(
                line,
                pick(
                    "请检查 CSV 引号。",
                    "Check CSV quoting.",
                    "請檢查 CSV 引號。",
                ),
            )
        };
        let mut fields = Vec::new();
        loop {
            // Don't allocate a String for each comma in a pathological file.
            if fields.len() == 128 {
                return Err(at(
                    line,
                    pick(
                        "CSV 最多 128 列。",
                        "Use at most 128 CSV columns.",
                        "CSV 最多 128 欄。",
                    ),
                ));
            }
            let mut field = String::new();
            if self.chars.next_if_eq(&'"').is_some() {
                loop {
                    match self.chars.next().ok_or_else(quotes)? {
                        '"' if self.chars.next_if_eq(&'"').is_none() => break,
                        '\n' => {
                            field.push('\n');
                            self.line += 1;
                        }
                        ch => field.push(ch),
                    }
                }
            } else {
                while let Some(ch) = self.chars.next_if(|ch| !matches!(ch, ',' | '\n' | '"')) {
                    field.push(ch);
                }
            }
            fields.push(field);
            match self.chars.next() {
                Some(',') => continue,
                Some('\n') => self.line += 1,
                None => (),
                _ => return Err(quotes()),
            }
            return Ok(Some((line, fields)));
        }
    }
}

#[derive(Default)]
struct Columns {
    title: Option<usize>,
    notes: Option<usize>,
    due: Option<usize>,
    status: Option<usize>,
    closed: Option<usize>,
}

impl Columns {
    fn from_header(line: usize, names: &[String]) -> Result<(Self, String), String> {
        let mut cols = Self::default();
        let mut unknown = Vec::new();
        for (i, raw) in names.iter().enumerate() {
            let name = raw.trim();
            let slot = match name.to_ascii_lowercase().as_str() {
                "标题" | "標題" | "title" => &mut cols.title,
                "备注" | "備註" | "notes" | "note" => &mut cols.notes,
                "截止时间" | "截止時間" | "截止" | "due" | "due date" => &mut cols.due,
                "状态" | "狀態" | "status" => &mut cols.status,
                "完成或跳过时间" | "完成或略過時間" | "completed or skipped" => {
                    &mut cols.closed
                }
                "清单" | "清單" | "list" | "计划日期" | "計畫日期" | "planned date" | "标签"
                | "標籤" | "tags" => continue,
                _ => {
                    unknown.push(name);
                    continue;
                }
            };
            if slot.replace(i).is_some() {
                return Err(at(
                    line,
                    pick(
                        "CSV 表头有重复字段。",
                        "Duplicate CSV header.",
                        "CSV 標題列有重複欄位。",
                    ),
                ));
            }
        }
        if cols.title.is_none() {
            return Err(at(
                line,
                pick(
                    "CSV 表头缺少标题列。",
                    "Missing Title column.",
                    "CSV 標題列缺少標題欄。",
                ),
            ));
        }
        let mut notice = pick(
            "CSV 仅导入标题、备注、截止。状态仅用于预选。",
            "CSV keeps title, notes and due. Status sets selection only.",
            "CSV 僅匯入標題、備註、截止。狀態僅供預選。",
        )
        .to_owned();
        if let Some(first) = unknown.first() {
            let mut name: String = first.chars().filter(|c| !c.is_control()).take(12).collect();
            if name.len() < first.len() || name.is_empty() {
                name.push('…');
            }
            let n = unknown.len();
            notice.push_str(&platform_win::tr_format!(
                " 已忽略 {n} 个未知列（{name}）。",
                " Ignored {n} unknown column(s) ({name}).",
                " 已略過 {n} 個未知欄（{name}）。"
            ));
        }
        Ok((cols, notice))
    }
}

pub(super) fn parse(text: &str) -> Result<Preview, String> {
    let mut records = Records {
        chars: text.chars().peekable(),
        line: 1,
    };
    let (line, names) = records
        .next()?
        .ok_or_else(|| pick("CSV 文件为空。", "Empty CSV file.", "CSV 檔案為空。"))?;
    let (cols, notice) = Columns::from_header(line, &names)?;
    let mut preview = Preview {
        rows: Vec::new(),
        notice,
    };
    while let Some((line, fields)) = records.next()? {
        if fields.len() != names.len() {
            return Err(at(
                line,
                pick(
                    "列数与 CSV 表头不符。",
                    "Column count differs from header.",
                    "欄數與 CSV 標題列不符。",
                ),
            ));
        }
        let get = |i: Option<usize>| i.map(|i| fields[i].as_str()).unwrap_or_default();
        let row = preview.add(line, get(cols.title), get(cols.notes), get(cols.due))?;
        let status = get(cols.status).trim();
        match state(status) {
            Some(State::Skipped) => row.closed(true),
            Some(State::Done) => row.closed(false),
            _ if !get(cols.closed).trim().is_empty() => row.closed(false),
            None if !status.is_empty() => row.exclude(pick(
                "状态未知，请核对",
                "Check unknown status",
                "狀態不明，請核對",
            )),
            _ => (),
        }
    }
    Ok(preview)
}
