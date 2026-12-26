//! Minimal single-sheet OOXML package. All five parts are short, bounded
//! UTF-8 documents. Store them directly to avoid a compression worker.
use std::fmt::Write;

pub(super) fn column(mut n: usize) -> String {
    let mut s = String::new();
    loop {
        s.insert(0, (b'A' + (n % 26) as u8) as char);
        if n < 26 {
            break;
        }
        n = n / 26 - 1;
    }
    s
}
fn escape(out: &mut String, value: &str) {
    for (index, c) in value.char_indices() {
        // Excel decodes _xHHHH_ even in inline strings. Escape the initial
        // underscore to keep literal identifiers, and CR before XML normalization.
        if c == '_'
            && value.as_bytes().get(index + 1..index + 7).is_some_and(|s| {
                s[0] == b'x' && s[1..5].iter().all(u8::is_ascii_hexdigit) && s[5] == b'_'
            })
        {
            out.push_str("_x005F_");
            continue;
        }
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\r' => out.push_str("&#13;"),
            '\t' | '\n' => out.push(c),
            '\u{fffe}' | '\u{ffff}' | '\0'..='\u{1f}' => {}
            _ => out.push(c),
        }
    }
}
pub(super) fn cell_ref(row: usize, col: usize) -> String {
    format!("{}{}", column(col), row + 1)
}
pub(super) fn encode(table: &super::Table) -> Vec<u8> {
    let rows = &table.rows;
    let merges = &table.merges;
    // Preserve blank outer rows and columns of a sparse selection.
    let end = cell_ref(rows.len() - 1, table.columns - 1);
    let mut sheet = format!(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="A1:{end}"/><sheetFormatPr defaultColWidth="20" defaultRowHeight="18"/><sheetData>"#,
    );
    for (i, row) in rows.iter().enumerate() {
        let number = i + 1;
        let _ = write!(sheet, r#"<row r="{number}">"#);
        for (col, text) in row {
            let _ = write!(
                sheet,
                r#"<c r="{}{number}" t="inlineStr"><is><t xml:space="preserve">"#,
                column(*col)
            );
            escape(&mut sheet, text);
            sheet.push_str("</t></is></c>");
        }
        sheet.push_str("</row>");
    }
    sheet.push_str("</sheetData>");
    if !merges.is_empty() {
        let _ = write!(sheet, r#"<mergeCells count="{}">"#, merges.len());
        for merge in merges {
            let start = cell_ref(merge.row, merge.col);
            let end = cell_ref(merge.row + merge.row_span - 1, merge.col + merge.col_span - 1);
            let _ = write!(sheet, r#"<mergeCell ref="{start}:{end}"/>"#);
        }
        sheet.push_str("</mergeCells>");
    }
    sheet.push_str("</worksheet>");
    let parts = [
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
        ),
        (
            "xl/workbook.xml",
            r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="表格" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
        ),
        ("xl/worksheets/sheet1.xml", sheet.as_str()),
    ];
    zip(&parts)
}

// ZIP32, stored UTF-8 documents with fixed ASCII entry names. Both the
// single-sheet workbook and the diagnostics bundle bound their input sizes.
pub(crate) fn zip(parts: &[(&'static str, &str)]) -> Vec<u8> {
    let capacity = 22
        + parts
            .iter()
            .map(|(name, text)| 76 + 2 * name.len() + text.len())
            .sum::<usize>();
    let mut out = Vec::with_capacity(capacity);
    let mut directory = Vec::new();
    for &(name, text) in parts {
        let mut crc = flate2::Crc::new();
        crc.update(text.as_bytes());
        let size = text.len() as u32;
        let offset = out.len() as u32;
        out.extend_from_slice(b"PK\x03\x04");
        directory.extend_from_slice(b"PK\x01\x02\x14\x00");
        for dest in [&mut out, &mut directory] {
            for field in [20u16, 0, 0, 0, 33] {
                dest.extend_from_slice(&field.to_le_bytes());
            }
            for field in [crc.sum(), size, size] {
                dest.extend_from_slice(&field.to_le_bytes());
            }
            dest.extend_from_slice(&(name.len() as u16).to_le_bytes());
            dest.extend_from_slice(&[0; 2]);
        }
        directory.extend_from_slice(&[0; 10]);
        directory.extend_from_slice(&offset.to_le_bytes());
        directory.extend_from_slice(name.as_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(text.as_bytes());
    }
    let offset = out.len() as u32;
    out.extend_from_slice(&directory);
    out.extend_from_slice(b"PK\x05\x06\0\0\0\0");
    for _ in 0..2 {
        out.extend_from_slice(&(parts.len() as u16).to_le_bytes());
    }
    out.extend_from_slice(&(directory.len() as u32).to_le_bytes());
    out.extend_from_slice(&offset.to_le_bytes());
    out.extend_from_slice(&[0; 2]);
    out
}

#[test]
fn literal_xml_escape_sequences_and_crlf_stay_text() {
    let mut xml = String::new();
    escape(&mut xml, " _x0041_ &\r\n_xZZZZ_ 001 ");
    assert_eq!(xml, " _x005F_x0041_ &amp;&#13;\n_xZZZZ_ 001 ");
}
