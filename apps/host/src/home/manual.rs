//! Local, per-account exclusions for automatic selection. Paths are private
//! to this preference and are never included in profile backups or IPC.
use crate::preferences::{self, Blob};
use std::path::Path;
use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
use zeroize::Zeroizing;

pub(crate) const KEY: &str = "SelectionManualAppsV1";
const LIMIT: usize = 64;
const MAX_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    Invalid,
    Duplicate,
    Full,
    Changed,
    Storage,
}

#[derive(Clone, PartialEq, Eq)]
struct Image {
    path: String,
    wide: Vec<u16>,
}

impl Image {
    // QueryFullProcessImageNameW returns a Win32 path. A file picker or
    // canonicalize() may return its extended-length spelling instead.
    fn parse(path: &str) -> Result<Self, Error> {
        let path = path.replace('/', "\\");
        let path = if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{rest}")
        } else {
            path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned()
        };
        let parts = if let Some(rest) = path.strip_prefix(r"\\") {
            if rest.split('\\').count() < 3 {
                return Err(Error::Invalid);
            }
            rest
        } else if matches!(
            path.as_bytes(),
            [b'a'..=b'z' | b'A'..=b'Z', b':', b'\\', ..]
        ) {
            &path[3..]
        } else {
            return Err(Error::Invalid);
        };
        if parts.split('\\').any(|part| {
            part.is_empty()
                || part.ends_with(['.', ' '])
                || part.contains([':', '*', '?', '"', '<', '>', '|'])
                || part.chars().any(|c| {
                    c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                })
        }) {
            return Err(Error::Invalid);
        }
        let wide: Vec<_> = path.encode_utf16().collect();
        if wide.len() > 32_766 {
            return Err(Error::Invalid);
        }
        Ok(Self { path, wide })
    }

    fn same(&self, other: &Self) -> bool {
        let result = unsafe {
            CompareStringOrdinal(
                self.wide.as_ptr(),
                self.wide.len() as i32,
                other.wide.as_ptr(),
                other.wide.len() as i32,
                1,
            )
        };
        // An undecidable comparison must not grant an automatic read.
        result == 0 || result == CSTR_EQUAL
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct List(Vec<Image>);

impl List {
    pub fn paths(&self) -> impl ExactSizeIterator<Item = &str> {
        self.0.iter().map(|app| app.path.as_str())
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub(crate) fn allows(&self, image: &str) -> bool {
        self.is_empty()
            || Image::parse(image)
                .is_ok_and(|app| !self.0.iter().any(|excluded| excluded.same(&app)))
    }

    fn insert(&mut self, path: &str) -> Result<(), Error> {
        let image = Image::parse(path)?;
        if !Path::new(&image.path)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            return Err(Error::Invalid);
        }
        if self.0.iter().any(|app| app.same(&image)) {
            return Err(Error::Duplicate);
        }
        if self.0.len() >= LIMIT {
            return Err(Error::Full);
        }
        self.0.push(image);
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn synthetic(path: &str) -> Self {
        let mut list = Self::default();
        list.insert(path).unwrap();
        list
    }

    // Only a user's explicit picker action touches a file. Neither loading
    // the list nor checking a gesture consults the filesystem.
    pub fn adding(mut self, path: &Path) -> Result<Self, Error> {
        if !path.is_absolute() || !path.is_file() {
            return Err(Error::Invalid);
        }
        let file = path.canonicalize().map_err(|_| Error::Invalid)?;
        self.insert(file.to_str().ok_or(Error::Invalid)?)?;
        Ok(self)
    }
    pub fn removing(&self, path: &str) -> Result<Self, Error> {
        let mut next = self.clone();
        let index = self
            .0
            .iter()
            .position(|app| app.path == path)
            .ok_or(Error::Changed)?;
        next.0.remove(index);
        Ok(next)
    }

    fn decode(value: Option<&[u8]>) -> Result<Self, Error> {
        let Some(sealed) = value else {
            return Ok(Self::default());
        };
        let raw = Blob::with_entropy(sealed, false, KEY.as_bytes()).map_err(|_| Error::Storage)?;
        let paths: Vec<String> = serde_json::from_slice(raw.data()).map_err(|_| Error::Storage)?;
        let mut list = Self::default();
        for path in paths {
            list.insert(&path)?;
        }
        Ok(list)
    }
    pub fn load() -> Result<Self, Error> {
        let bytes = preferences::binary(KEY, MAX_BYTES).map_err(|_| Error::Storage)?;
        Self::decode(bytes.as_deref())
    }
    fn encode(&self) -> Result<Blob, Error> {
        let raw = Zeroizing::new(
            serde_json::to_vec(&self.paths().collect::<Vec<_>>()).map_err(|_| Error::Storage)?,
        );
        let blob = Blob::with_entropy(&raw, true, KEY.as_bytes()).map_err(|_| Error::Storage)?;
        if blob.data().len() > MAX_BYTES {
            return Err(Error::Full);
        }
        Ok(blob)
    }
    // None is reserved for an explicitly confirmed reset of unreadable
    // preferences. Never replace a list that has since become readable.
    pub fn save(&self, expected: Option<&Self>) -> Result<(), Error> {
        if (expected.is_none() && !self.is_empty()) || Self::load().ok().as_ref() != expected {
            return Err(Error::Changed);
        }
        let blob = self.encode()?;
        preferences::set_binary(KEY, blob.data())
            .then_some(())
            .ok_or(Error::Storage)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_basename_is_distinct_after_a_protected_restart_and_removal() {
        let mut list = List::decode(None).unwrap();
        assert!(list.is_empty());
        list.insert(r"\\?\D:\Synthetic\Ω\Editor.exe").unwrap();
        assert_eq!(
            list.insert("d:/synthetic/ω/editor.EXE"),
            Err(Error::Duplicate)
        );
        let sealed = list.encode().unwrap();
        assert!(!sealed.data().windows(9).any(|w| w == b"Synthetic"));
        let restored = List::decode(Some(sealed.data())).unwrap();
        assert!(!restored.allows(r"d:\synthetic\ω\Editor.exe"));
        assert!(restored.allows(r"D:\Other\Editor.exe"));
        assert!(restored.allows(r"D:\Synthetic\Ω\Editor2.exe"));
        assert!(!restored.allows("Editor.exe"));
        let removed = restored.removing(restored.paths().next().unwrap()).unwrap();
        let sealed = removed.encode().unwrap();
        assert!(
            List::decode(Some(sealed.data()))
                .unwrap()
                .allows(r"D:\Synthetic\Ω\Editor.exe")
        );
    }

    #[test]
    fn unreadable_rules_never_decode_as_an_empty_allow_list() {
        assert!(List::decode(Some(b"invalid")).is_err());
        let mut list = List::default();
        for path in [
            "editor.exe",
            "D:editor.exe",
            r"D:\..\editor.exe",
            r"\\.\device\x.exe",
            r"D:\folder\bad*.exe",
            r"D:\app.exe:other.exe",
            r"D:\test.txt",
            "D:\\\u{202e}app.exe",
        ] {
            assert_eq!(list.insert(path), Err(Error::Invalid), "{path:?}");
        }
        list.insert(r"\\?\UNC\server\folder\app.exe").unwrap();
        assert!(!list.allows(r"\\server\FOLDER\APP.exe"));
        assert!(list.allows(r"\\server\other\APP.exe"));
        for i in 1..LIMIT {
            list.insert(&format!(r"D:\synthetic\{i}.exe")).unwrap();
        }
        assert_eq!(list.insert(r"D:\overflow.exe"), Err(Error::Full));
    }

    #[test]
    fn picker_resolves_a_synthetic_program_without_executing_it() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .unwrap()
            .join(format!(".tmp-manual-picker-{}", std::process::id()));
        std::fs::create_dir(&folder).unwrap();
        let file = folder.join("synthetic.exe");
        let handle = std::fs::File::create_new(&file).unwrap();
        drop(handle);
        let list = List::default().adding(&file);
        let canonical = file.canonicalize().unwrap();
        std::fs::remove_file(&file).unwrap();
        std::fs::remove_dir(folder).unwrap();
        assert!(!list.unwrap().allows(canonical.to_str().unwrap()));
        assert!(matches!(List::default().adding(&file), Err(Error::Invalid)));
    }
}
