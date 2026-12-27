//! Sparse, zero-based coordinates shared by the grid, keyboard and both writers.
use super::{Result, Table, xlsx};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, PartialOrd, Ord)]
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
    pub fn check_selection(&self, rect: Rect) -> Result<()> {
        if rect.first.row > rect.last.row
            || rect.first.col > rect.last.col
            || rect.last.row >= self.rows.len()
            || rect.last.col >= self.columns
        {
            return Err(super::LIMIT);
        }
        let columns = rect.first.col..=rect.last.col;
        if !self.rows[rect.first.row..=rect.last.row]
            .iter()
            .flatten()
            .any(|(col, text)| columns.contains(col) && !text.is_empty())
        {
            return Err("所选单元格为空");
        }
        Ok(())
    }

    // Run on the file worker. Copy only sparse entries inside the rectangle.
    // A clipped merge is flattened: its text belongs to the original upper
    // left cell and cannot be pulled in from an unselected row or column.
    pub fn selected_table(&self, rect: Rect) -> Result<Self> {
        self.check_selection(rect)?;
        let first = rect.first;
        let last = rect.last;
        let rows = self.rows[first.row..=last.row]
            .iter()
            .map(|row| {
                row.iter()
                    .filter(|(col, _)| (first.col..=last.col).contains(col))
                    .map(|(col, text)| (col - first.col, text.clone()))
                    .collect()
            })
            .collect();
        let merges = self
            .merges
            .iter()
            .filter_map(|m| {
                if m.row < first.row
                    || m.col < first.col
                    || m.row + m.row_span > last.row + 1
                    || m.col + m.col_span > last.col + 1
                {
                    return None;
                }
                Some(super::Merge {
                    row: m.row - first.row,
                    col: m.col - first.col,
                    ..*m
                })
            })
            .collect();
        Ok(Self {
            rows,
            columns: last.col - first.col + 1,
            merges,
            review: Default::default(),
        })
    }

    pub fn get(&self, p: Pos) -> &str {
        let row = &self.rows[p.row];
        row.binary_search_by_key(&p.col, |cell| cell.0)
            .map(|i| row[i].1.as_str())
            .unwrap_or("")
    }

    // Only the upper-left cell of a merged range contains a value in XLSX.
    // Leave the other cells empty in TSV too. Never pull in an omitted column.
    pub fn tsv(&self, rect: Rect) -> Result<Text> {
        self.check_selection(rect)?;
        let mut value = String::new();
        let mut formula = false;
        for row in rect.first.row..=rect.last.row {
            if row != rect.first.row {
                value.push_str("\r\n");
            }
            for col in rect.first.col..=rect.last.col {
                if col != rect.first.col {
                    value.push('\t');
                }
                let text = self.get(Pos { row, col });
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
        Ok(Text { value, formula })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::Merge;

    fn sample() -> Table {
        Table {
            review: Default::default(),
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
    fn save_publishes_only_the_approved_columns_after_preview() {
        use crate::table::{SaveTarget, Workbook};
        use std::{fs, path::Path, sync::Arc};
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(format!(".tmp-selected-table-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let path = root.join("selection.xlsx");
        let book = Workbook(Arc::new(sample()));
        let mut s = Selection::default();
        s.start(Kind::Columns, Pos { row: 0, col: 1 }, false);
        let target = SaveTarget {
            path: path.clone(),
            source: Arc::downgrade(&book.0),
            selection: Some(s.range(&book.0)),
        };
        assert_eq!(target.file_name(), path.file_name());
        book.save(target).unwrap();
        let bytes = fs::read(&path).unwrap();
        fs::remove_file(path).unwrap();
        fs::remove_dir(root).unwrap();
        let xml = String::from_utf8_lossy(&bytes);
        assert!(xml.contains(r#"<dimension ref="A1:A3"/>"#));
        assert!(xml.contains(" 001 ") && xml.contains("a\tb"));
        assert!(!xml.contains("private") && !xml.contains("merged"));
        assert!(!xml.contains("12345678901234567890") && !xml.contains("=1+1"));
    }

    #[test]
    fn export_selection_is_rebased_sparse_text_only_and_cannot_cross_workbooks() {
        use crate::table::{SaveTarget, Workbook};
        use std::sync::Arc;
        let mut rows = vec![vec![]; 9];
        rows[0] = vec![(1, "outside-top".into())];
        rows[1] = vec![
            (0, "outside-left".into()),
            (1, "0012".into()),
            (3, "=1+1".into()),
        ];
        rows[2] = vec![(1, " <A>&\r\n_x0041_ ".into()), (4, "outside-right".into())];
        rows[3] = vec![(0, "outside-merged".into()), (3, "in clipped merge".into())];
        rows[4] = vec![(1, "whole merge".into())];
        rows[8] = vec![(2, "outside-bottom".into())];
        let merge = |row, col, row_span, col_span| Merge {
            row,
            col,
            row_span,
            col_span,
        };
        let book = Workbook(Arc::new(Table {
            review: Default::default(),
            columns: 5,
            rows,
            merges: vec![merge(3, 0, 1, 2), merge(3, 3, 1, 2), merge(4, 1, 2, 2)],
        }));
        let mut s = Selection::default();
        s.start(Kind::Cells, Pos { row: 7, col: 3 }, false);
        s.start(Kind::Cells, Pos { row: 1, col: 1 }, true);
        let rect = s.range(&book.0);
        assert_eq!(rect.address(), "B2 – D8");
        let mut target = SaveTarget {
            source: Arc::downgrade(&book.0),
            path: "synthetic.xlsx".into(),
            selection: Some(rect),
        };
        let bytes = book.encode(&target).unwrap();
        let xml = String::from_utf8_lossy(&bytes);
        assert!(xml.contains(r#"<dimension ref="A1:C7"/>"#));
        assert!(xml.contains(r#"<c r="A1" t="inlineStr"><is><t xml:space="preserve">0012</t>"#));
        assert!(xml.contains(r#"<c r="C1" t="inlineStr"><is><t xml:space="preserve">=1+1</t>"#));
        assert!(xml.contains(" &lt;A&gt;&amp;&#13;\n_x005F_x0041_ "));
        assert!(xml.contains(r#"<row r="7"></row>"#));
        assert!(xml.contains("in clipped merge"));
        assert!(xml.contains(r#"<mergeCells count="1"><mergeCell ref="A4:B5"/>"#));
        assert!(!xml.contains("outside-"));
        assert!(!xml.contains("<f>") && !xml.contains("<f "));
        assert!(!xml.contains("sharedStrings"));
        let other = Workbook(Arc::new(sample()));
        assert!(other.encode(&target).is_err());
        target.selection = Some(Rect {
            first: Pos { row: 3, col: 1 },
            last: Pos { row: 3, col: 1 },
        });
        assert_eq!(book.encode(&target).unwrap_err(), "所选单元格为空");
        target.selection = Some(Rect {
            first: rect.last,
            last: rect.first,
        });
        assert!(book.encode(&target).is_err());
        target.selection = Some(Rect {
            first: rect.first,
            last: Pos { row: 9, col: 3 },
        });
        assert!(book.encode(&target).is_err());
        target.selection = None;
        let full = book.encode(&target).unwrap();
        assert!(String::from_utf8_lossy(&full).contains("outside-merged"));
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
        let bytes = xlsx::encode(&t);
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
        review: Default::default(),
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
    let selected = t.selected_table(rect).unwrap();
    assert_eq!(selected.rows.iter().map(Vec::len).sum::<usize>(), 1);
    assert!(String::from_utf8_lossy(&xlsx::encode(&selected)).contains("A1:IV2048"));
}
