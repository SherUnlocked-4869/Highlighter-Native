//! A lexical check only. The assumed destination never leaves this module as
//! a path. It is neither opened nor used to construct a file operation.
use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};

const TRIAL_LIMIT: usize = 32_767;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Problem {
    Empty,
    Separator,
    Forbidden,
    Trailing,
    Reserved,
    AppDevice,
    AppControl,
    Uncertain,
}

fn device_name(stem: &str, include_app_rules: bool) -> bool {
    let port = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    matches!(stem, "CON" | "AUX" | "PRN" | "NUL")
        || port.is_some_and(|v| v.chars().count() == 1 && "123456789¹²³".contains(v))
        || (include_app_rules && (matches!(stem, "CONIN$" | "CONOUT$") || port == Some("0")))
}

fn problems(name: &str) -> Vec<Problem> {
    use Problem::*;
    if name.is_empty() {
        return vec![Empty];
    }
    let mut issues = Vec::new();
    if name.contains(['\\', '/']) {
        issues.push(Separator);
    }
    if name
        .chars()
        .any(|c| c <= '\u{1f}' || "<>:\"|?*".contains(c))
    {
        issues.push(Forbidden);
    }
    if name.ends_with([' ', '.']) {
        issues.push(Trailing);
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if device_name(&stem, false) {
        issues.push(Reserved);
    } else if device_name(stem.trim_end(), true) {
        // The app's attachment filter also trims Unicode whitespace.
        issues.push(AppDevice);
    }
    if name.chars().any(|c| c > '\u{1f}' && c.is_control()) {
        issues.push(AppControl);
    }
    if name.contains(char::REPLACEMENT_CHARACTER) {
        issues.push(Uncertain);
    }
    issues
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Destination {
    None,
    Unsupported,
    Prefix(usize),
}

impl Destination {
    pub(super) fn parse(value: &str) -> Self {
        if value.is_empty() {
            return Self::None;
        }
        let bytes = value.as_bytes();
        if bytes.len() < 3
            || !bytes[0].is_ascii_alphabetic()
            || &bytes[1..3] != b":\\"
            || value.encode_utf16().take(TRIAL_LIMIT + 1).count() > TRIAL_LIMIT
        {
            return Self::Unsupported;
        }
        let tail = &value[3..];
        if !tail.is_empty()
            && tail
                .strip_suffix('\\')
                .unwrap_or(tail)
                .split('\\')
                .any(|part| !problems(part).is_empty())
        {
            return Self::Unsupported;
        }
        Self::Prefix(value.encode_utf16().count() + usize::from(!value.ends_with('\\')))
    }

    /// Includes the separator and the terminal NUL used by legacy Win32 APIs.
    pub(super) fn units(self, row: &Row) -> Option<usize> {
        if let Self::Prefix(prefix) = self {
            Some(prefix + row.wide.len() + 1)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Collision {
    Different,
    Same,
    Possible,
    Unknown,
}

fn compare(a: &[u16], b: &[u16]) -> Collision {
    if a.is_empty() || b.is_empty() {
        return Collision::Different;
    }
    if a == b {
        return Collision::Same;
    }
    // Use ordinal Windows casing. Linguistic collation and Unicode lowercase
    // mappings need not match the system's file name comparison.
    let result =
        unsafe { CompareStringOrdinal(a.as_ptr(), a.len() as i32, b.as_ptr(), b.len() as i32, 1) };
    match result {
        CSTR_EQUAL => Collision::Possible,
        0 => Collision::Unknown,
        _ => Collision::Different,
    }
}

pub(super) struct Row {
    pub(super) original: String,
    pub(super) folder: String,
    pub(super) trial: String,
    pub(super) problems: Vec<Problem>,
    wide: Vec<u16>,
    links: Vec<Collision>,
}

impl Row {
    pub(super) fn next(&self, index: usize, kind: Collision) -> Option<usize> {
        let n = self.links.len();
        (1..n)
            .map(|offset| (index + offset) % n)
            .find(|&i| self.links[i] == kind)
    }

    pub(super) fn warning(&self, destination: Destination) -> bool {
        !self.problems.is_empty()
            || self.links.iter().any(|&v| v != Collision::Different)
            || destination.units(self).is_some_and(|units| units > 260)
    }
}

pub(super) struct Draft(pub(super) Vec<Row>);

impl Draft {
    pub(super) fn new(paths: &[String]) -> Option<Self> {
        if paths.is_empty() || paths.len() > 128 {
            return None;
        }
        let mut draft = Self(Vec::with_capacity(paths.len()));
        for path in paths {
            let start = path.rfind(['\\', '/']).map_or(0, |i| i + 1);
            let (folder, name) = path.split_at(start);
            let wide = encode(name)?;
            let mut row = Row {
                original: name.to_owned(),
                trial: name.to_owned(),
                folder: folder.to_owned(),
                problems: problems(name),
                wide,
                links: vec![Collision::Different; paths.len()],
            };
            let i = draft.0.len();
            for (j, previous) in draft.0.iter_mut().enumerate() {
                let outcome = compare(&row.wide, &previous.wide);
                row.links[j] = outcome;
                previous.links[i] = outcome;
            }
            draft.0.push(row);
        }
        Some(draft)
    }

    // Re-evaluate only the pairs involving the edited row. File order and
    // original names never change, including on a failed or cancelled edit.
    pub(super) fn edit(&mut self, index: usize, value: &str) -> bool {
        let Some(row) = self.0.get_mut(index) else {
            return false;
        };
        if value == row.trial {
            return true;
        }
        let Some(wide) = encode(value) else {
            return false;
        };
        row.wide = wide;
        row.trial = value.to_owned();
        row.problems = problems(value);
        for j in 0..self.0.len() {
            if index == j {
                continue;
            }
            let outcome = compare(&self.0[index].wide, &self.0[j].wide);
            self.0[index].links[j] = outcome;
            self.0[j].links[index] = outcome;
        }
        true
    }
}

fn encode(value: &str) -> Option<Vec<u16>> {
    let wide: Vec<u16> = value.encode_utf16().take(TRIAL_LIMIT + 1).collect();
    (wide.len() <= TRIAL_LIMIT).then_some(wide)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conflicts_are_bidirectional_and_trial_edits_never_change_the_source_paths() {
        use Collision::*;
        let paths = [
            r"C:\A\Report.pdf".into(),
            r"D:\B\report.pdf".into(),
            r"E:\C\Report.pdf".into(),
        ];
        let mut group = Draft::new(&paths).unwrap();
        assert_eq!(group.0[0].next(0, Possible), Some(1));
        assert_eq!(group.0[0].next(0, Same), Some(2));
        assert_eq!(group.0[2].next(2, Same), Some(0));
        assert!(group.edit(1, "Report.pdf"));
        for (i, row) in group.0.iter().enumerate() {
            assert_eq!(row.next(i, Same), Some((i + 1) % 3));
            assert_eq!(row.next(i, Possible), None);
        }
        assert!(group.edit(1, "报告（二）.pdf"));
        assert!(!group.0[1].warning(Destination::None));
        assert_eq!(group.0[0].next(0, Same), Some(2));
        let original = group.0[1].original.clone();
        assert!(group.edit(1, &original));
        assert_eq!(group.0[1].next(1, Possible), Some(2));
        for (row, path) in group.0.iter().zip(paths) {
            assert_eq!(format!("{}{}", row.folder, row.original), path);
        }
    }

    #[test]
    fn ordinal_matches_do_not_silently_normalize_unicode_spelling() {
        use Collision::*;
        let mut rows = Draft::new(&[
            r"A:\a\Résumé".into(),
            r"B:\b\RÉSUMÉ".into(),
            "C:\\c\\Re\u{301}sume\u{301}".into(),
        ])
        .unwrap();
        assert_eq!(rows.0[0].next(0, Possible), Some(1));
        assert_eq!(rows.0[0].next(0, Same), None);
        assert!(!rows.0[2].warning(Destination::None));
        assert!(rows.edit(1, ""));
        assert!(!rows.0[0].warning(Destination::None));
        assert_eq!(rows.0[1].problems, [Problem::Empty]);
    }

    #[test]
    fn names_and_the_apps_todo_import_policy_have_separate_warnings() {
        use Problem::*;
        for name in [
            "NUL.tar.gz",
            "cOm¹.txt",
            "LPT²",
            "COM³.bak",
            "con .txt",
            "PRN",
            "AuX",
        ] {
            assert_eq!(problems(name), [Reserved], "{name}");
        }
        for name in [
            "COM0",
            "LPT0.log",
            "CONOUT$",
            "conin$.txt",
            "CON\u{a0}.txt",
            "COM1\u{3000}.txt",
        ] {
            assert_eq!(problems(name), [AppDevice], "{name}");
        }
        for name in [".env", ".config.json", "COM10", "LPT00", "合同📎.pdf"] {
            assert!(problems(name).is_empty(), "{name}");
        }
        assert_eq!(problems(""), [Empty]);
        assert_eq!(problems("A."), [Trailing]);
        assert_eq!(problems("A "), [Trailing]);
        assert_eq!(problems("a\\b/c"), [Separator]);
        assert_eq!(problems("q\u{7f}"), [AppControl]);
        assert_eq!(problems("file�"), [Uncertain]);
        for c in "\0\t\r\n\u{1f}<>:\"|?*".chars() {
            assert_eq!(problems(&format!("A{c}B")), [Forbidden]);
        }
    }

    #[test]
    fn only_ordinary_absolute_directories_get_a_legacy_length_estimate() {
        use Destination::*;
        assert_eq!(Destination::parse(""), None);
        for value in [
            r"D:",
            r"C:\\",
            r"D:\temp\\",
            r"C:\..\x",
            r"\\server\share",
            r"\\?\C:\",
            r"C:\nul.x",
            r"D:/x",
            r"C:\doc.",
            r"C:\A\\B",
            "C:\\a\0b",
            "D:\\a ",
        ] {
            assert_eq!(Destination::parse(value), Unsupported, "{value}");
        }
        for dir in [r"D:\目标", r"D:\目标\"] {
            assert_eq!(Destination::parse(dir), Prefix(6));
        }
        let d = Destination::parse(r"C:\");
        let mut group = Draft::new(&["name".into()]).unwrap();
        for (units, warning) in [(259, false), (260, true)] {
            assert!(group.edit(0, &format!("{}📎", "a".repeat(units - 3 - 2))));
            assert_eq!(d.units(&group.0[0]), Some(units + 1));
            assert_eq!(group.0[0].warning(d), warning);
        }
    }

    #[test]
    fn never_truncate_or_reorder_a_large_trial_name() {
        let paths: Vec<_> = (0..128).map(|i| format!(r"C:\A{i}\A")).collect();
        let mut group = Draft::new(&paths).unwrap();
        assert_eq!(group.0[127].next(127, Collision::Same), Some(0));
        assert!(!group.edit(0, &"📎".repeat(16_384)));
        assert_eq!(group.0[0].trial, "A");
        assert!(group.edit(0, "📎"));
        assert_eq!(group.0[127].next(127, Collision::Same), Some(1));
        assert!(Draft::new(&vec!["".into(); 129]).is_none());
    }
}
