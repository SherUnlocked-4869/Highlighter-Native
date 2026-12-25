//! Sparse, zero-based coordinates shared by the grid, keyboard and TSV writer.
use super::{Result, Table, xlsx};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct Pos {
    pub row: usize,
    pub col: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Kind {
    #[default]
    Cells,
    Rows,
    Columns,
    All,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Selection {
    anchor: Pos,
    pub tip: Pos,
    pub kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Rect {
    pub first: Pos,
    pub last: Pos,
}

impl Selection {
    pub fn start(&mut self, kind: Kind, tip: Pos, extend: bool) {
        if !extend {
            self.anchor = tip;
        }
        self.tip = tip;
        self.kind = kind;
    }

    pub fn range(self, table: &Table) -> Rect {
        let a = self.anchor;
        let b = self.tip;
        let rows = matches!(self.kind, Kind::Columns | Kind::All);
        let cols = matches!(self.kind, Kind::Rows | Kind::All);
        Rect {
            first: Pos {
                row: if rows { 0 } else { a.row.min(b.row) },
                col: if cols { 0 } else { a.col.min(b.col) },
            },
            last: Pos {
                row: if rows {
                    table.rows.len() - 1
                } else {
                    a.row.max(b.row)
                },
                col: if cols {
                    table.columns - 1
                } else {
                    a.col.max(b.col)
                },
            },
        }
    }
}

impl Rect {
    pub fn address(self) -> String {
        let a = xlsx::cell_ref(self.first.row, self.first.col);
        if self.first == self.last {
            return a;
        }
        let b = xlsx::cell_ref(self.last.row, self.last.col);
        format!("{a} – {b}")
    }
}

pub(super) struct Text {
    pub value: String,
    pub formula: bool,
}

impl Table {
    pub fn get(&self, p: Pos) -> &str {
        let row = &self.rows[p.row];
        row.binary_search_by_key(&p.col, |cell| cell.0)
            .map(|i| row[i].1.as_str())
            .unwrap_or("")
    }

    // Only the upper-left cell of a merged range contains a value in XLSX.
    // Leave the other cells empty in TSV too. Never pull in an omitted column.
    pub fn tsv(&self, rect: Rect) -> Result<Text> {
        if rect.last.row >= self.rows.len() || rect.last.col >= self.columns {
            return Err(super::LIMIT);
        }
        let mut value = String::new();
        let mut formula = false;
        let mut nonempty = false;
        for row in rect.first.row..=rect.last.row {
            if row != rect.first.row {
                value.push_str("\r\n");
            }
            for col in rect.first.col..=rect.last.col {
                if col != rect.first.col {
                    value.push('\t');
                }
                let text = self.get(Pos { row, col });
                nonempty |= !text.is_empty();
                if text.contains('\0') {
                    return Err("表格含不支持的字符，请导出 XLSX");
                }
                formula |= text.split(['\r', '\n', '\t']).any(|field| {
                    let s = field.trim_start_matches(|c: char| {
                        c.is_whitespace() || matches!(c, '\u{feff}' | '"' | '\u{200b}')
                    });
                    s.starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠'])
                });
                if text.contains(['\r', '\n', '\t', '"']) {
                    value.push('"');
                    for ch in text.chars() {
                        if ch == '"' {
                            value.push('"');
                        }
                        value.push(ch);
                    }
                    value.push('"');
                } else {
                    value.push_str(text);
                }
                if value.len() > 8 * 1024 * 1024 {
                    return Err(super::LIMIT);
                }
            }
        }
        if !nonempty {
            return Err("所选单元格为空");
        }
        Ok(Text { value, formula })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::Merge;

    fn sample() -> Table {
        Table {
            columns: 4,
            rows: vec![
                vec![
                    (0, "private".into()),
                    (1, " 001 ".into()),
                    (2, "12345678901234567890".into()),
                ],
                vec![
                    (1, "a\tb".into()),
                    (2, "line\n\"2\"".into()),
                    (3, " =1+1".into()),
                ],
                vec![(0, "merged".into()), (3, "末尾".into())],
            ],
            merges: vec![Merge {
                row: 2,
                col: 0,
                row_span: 1,
                col_span: 3,
            }],
        }
    }

    #[test]
    fn reverse_drag_keeps_only_the_selected_text_and_quotes_tsv_delimiters() {
        let t = sample();
        let mut s = Selection::default();
        s.start(Kind::Cells, Pos { row: 1, col: 2 }, false);
        s.start(Kind::Cells, Pos { row: 0, col: 1 }, true);
        let rect = s.range(&t);
        assert_eq!(rect.address(), "B1 – C2");
        let text = t.tsv(rect).unwrap();
        assert!(!text.formula);
        assert_eq!(
            text.value,
            " 001 \t12345678901234567890\r\n\"a\tb\"\t\"line\n\"\"2\"\"\""
        );
        s.kind = Kind::Columns;
        assert_eq!(t.tsv(s.range(&t)).unwrap().value, text.value + "\r\n\t");
        s.start(Kind::Cells, Pos { row: 2, col: 1 }, false);
        assert!(t.tsv(s.range(&t)).is_err());
    }

    #[test]
    fn headers_include_blanks_and_only_warn_for_selected_formula_like_cells() {
        let mut t = sample();
        let mut s = Selection::default();
        s.start(Kind::Rows, Pos { row: 2, col: 0 }, false);
        assert_eq!(t.tsv(s.range(&t)).unwrap().value, "merged\t\t\t末尾");
        s.kind = Kind::All;
        let all = s.range(&t);
        assert_eq!(all.address(), "A1 – D3");
        for v in [
            " =1+1",
            " +SUM(A1)",
            "-1+2",
            "\u{feff}@x",
            "ok\n＝x",
            "a\t=1",
        ] {
            t.rows[1][2].1 = v.to_owned();
            assert!(t.tsv(all).unwrap().formula);
        }
        t.rows[1][2].1 = "=1+1".to_owned();
        let bytes = xlsx::encode(&t.rows, &t.merges);
        let encoded = String::from_utf8_lossy(&bytes);
        for value in ["=1+1", " 001 ", "12345678901234567890"] {
            assert!(encoded.contains(&format!("xml:space=\"preserve\">{value}</t>")));
        }
        assert!(!encoded.contains("<f>"));
        assert!(encoded.contains("t=\"inlineStr\""));
        assert!(encoded.contains("A3:C3"));
    }
}

#[test]
fn maximum_sparse_range_keeps_empty_columns_without_allocating_cell_objects() {
    let mut rows = vec![vec![]; 2048];
    rows[2047] = vec![(255, "end".to_owned())];
    let t = Table {
        columns: 256,
        rows,
        merges: vec![],
    };
    let s = Selection {
        kind: Kind::All,
        ..Default::default()
    };
    let rect = s.range(&t);
    assert_eq!(rect.address(), "A1 – IV2048");
    let text = t.tsv(rect).unwrap().value;
    assert_eq!(text.len(), 2048 * 255 + 2047 * 2 + 3);
    assert!(text.ends_with("\tend"));
}
