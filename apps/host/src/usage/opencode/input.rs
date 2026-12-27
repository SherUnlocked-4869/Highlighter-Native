//! Keep JSON borrowed from SQLite for the duration of one visit. Sort only
//! row identifiers on ordinary tables, so a missing index never puts every
//! message body into SQLite's sorter.
use super::{DETAIL_SQL_LIMIT, Parent, SessionMeta, Sessions, label, project_of};
use rusqlite::{
    Connection, Row,
    types::{Value, ValueRef},
};
use std::collections::{HashMap, HashSet};

pub(super) struct RawRow<'a> {
    pub id: Option<String>,
    pub session_id: Option<String>,
    pub time_created: Option<i64>,
    pub kind: Option<String>,
    pub message_id: Option<String>,
    pub data: Option<&'a str>,
}

fn text(value: Value) -> Option<String> {
    match value {
        Value::Text(s) => Some(s),
        Value::Integer(i) => Some(i.to_string()),
        Value::Real(f) => Some(f.to_string()),
        _ => None,
    }
}

fn decode<'a>(row: &'a Row<'_>) -> rusqlite::Result<RawRow<'a>> {
    let time_created = match row.get::<_, Value>(2)? {
        Value::Integer(i) => Some(i),
        Value::Real(f) if f.is_finite() => Some(f.trunc() as i64),
        Value::Text(s) => s.trim().parse().ok(),
        _ => None,
    };
    Ok(RawRow {
        id: text(row.get(0)?),
        session_id: text(row.get(1)?),
        time_created,
        kind: text(row.get(3)?),
        message_id: text(row.get(4)?),
        data: match row.get_ref(5)? {
            ValueRef::Text(raw) => std::str::from_utf8(raw).ok(),
            _ => None,
        },
    })
}

pub(super) struct Input<'a> {
    conn: &'a Connection,
    name: &'static str,
    columns: HashSet<String>,
}

impl<'a> Input<'a> {
    // All identifiers are fixed by the reader, never supplied by database rows.
    pub fn open(conn: &'a Connection, name: &'static str) -> rusqlite::Result<Option<Self>> {
        let mut stmt = conn.prepare(&format!("PRAGMA table_info(\"{name}\")"))?;
        let columns = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<rusqlite::Result<HashSet<_>>>()?;
        Ok((!columns.is_empty()).then_some(Self {
            conn,
            name,
            columns,
        }))
    }

    fn expr(&self, column: &str) -> String {
        if self.columns.contains(column) {
            format!("\"{column}\"")
        } else {
            "NULL".into()
        }
    }

    fn newest(&self) -> String {
        let limit = if self.name == "part" {
            format!(" LIMIT {}", DETAIL_SQL_LIMIT + 1)
        } else {
            String::new()
        };
        format!(
            "ORDER BY CAST({} AS TEXT) COLLATE BINARY DESC{limit}",
            self.expr("id")
        )
    }

    pub fn parent_ids(&self) -> rusqlite::Result<HashMap<String, Option<Parent>>> {
        if !self.columns.contains("message_id") {
            return Ok(HashMap::new());
        }
        let sql = format!("SELECT message_id FROM \"{}\" {}", self.name, self.newest());
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query([])?;
        let mut parents = HashMap::new();
        while let Some(row) = rows.next()? {
            if let Some(id) = text(row.get(0)?) {
                parents.insert(id, None);
            }
        }
        Ok(parents)
    }

    pub fn visit(&self, mut visit: impl FnMut(i64, &RawRow<'_>) -> bool) -> rusqlite::Result<()> {
        let name = self.name;
        let modern = name == "session_message";
        let kind = if modern {
            self.expr("type")
        } else {
            "NULL".into()
        };
        let fields = format!(
            "{}, {}, {}, {kind}, {}, {}",
            self.expr("id"),
            self.expr("session_id"),
            self.expr("time_created"),
            self.expr("message_id"),
            self.expr("data")
        );
        let filter = if modern {
            if !self.columns.contains("type") {
                return Ok(());
            }
            "WHERE type COLLATE BINARY IN ('assistant','user','skill')"
        } else {
            ""
        };
        let order = self.newest();
        let ordered = format!("FROM \"{name}\" {filter} {order}");
        if !self
            .columns
            .iter()
            .any(|c| c.eq_ignore_ascii_case("_rowid_"))
            && let Ok(mut ids) = self.conn.prepare(&format!("SELECT _rowid_ {ordered}"))
        {
            let mut lookup = self.conn.prepare(&format!(
                "SELECT {fields} FROM \"{name}\" WHERE _rowid_ = ?1"
            ))?;
            let mut ids = ids.query([])?;
            while let Some(id) = ids.next()? {
                let position = id.get::<_, i64>(0)?;
                let keep =
                    lookup.query_row([position], |row| Ok(visit(position, &decode(row)?)))?;
                if !keep {
                    break;
                }
            }
        } else {
            // Legacy WITHOUT ROWID tables still support an ordered cursor.
            let mut stmt = self
                .conn
                .prepare(&format!("SELECT {fields}, row_number() OVER () {ordered}"))?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                if !visit(row.get(6)?, &decode(row)?) {
                    break;
                }
            }
        }
        Ok(())
    }
}

pub(super) fn read_sessions(conn: &Connection, name: &'static str) -> rusqlite::Result<Sessions> {
    let mut result = HashMap::new();
    let Some(table) = Input::open(conn, name)? else {
        return Ok(result);
    };
    let sql = format!(
        "SELECT {}, {}, {} FROM \"{name}\"",
        table.expr("id"),
        table.expr("title"),
        table.expr("directory")
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let Some(id) = text(row.get(0)?) else {
            continue;
        };
        let title = label(text(row.get(1)?).as_deref(), 160);
        let directory = text(row.get(2)?);
        let project = directory
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|dir| project_of(Some(dir)));
        result.insert(id, SessionMeta { title, project });
    }
    Ok(result)
}
