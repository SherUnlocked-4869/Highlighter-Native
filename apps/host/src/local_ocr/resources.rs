//! The engine is a sibling of the Native host. There is no user-configured
//! executable, PATH lookup, original app dependency or model download.
use crate::sha256::Sha256;
use serde::Deserialize;
use std::{
    fs::File,
    io::Read,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Paddle,
    Windows,
}

#[derive(Deserialize)]
struct Resource {
    name: String,
    size: u64,
    sha256: String,
}

fn open(path: &Path) -> Option<File> {
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    (meta.is_file() && meta.len() > 0 && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
        .then_some(file)
}

// Hold non-writable, non-deletable handles from validation through worker
// initialization. Reuse a single scratch buffer even for the runtime DLL.
pub(super) struct Package {
    pub(super) exe: PathBuf,
    _files: Vec<File>,
}

impl Package {
    pub(super) fn open(cancel: &AtomicBool) -> Option<Self> {
        let exe = std::env::current_exe()
            .ok()?
            .with_file_name("highlighter-ocr.exe");
        let mut files = vec![open(&exe)?];
        let manifest: [Resource; 4] =
            serde_json::from_str(include_str!("../../../ocr/resources.json")).ok()?;
        let mut chunk = vec![0u8; 256 * 1024];
        for entry in manifest {
            let mut file = open(&exe.with_file_name(entry.name))?;
            if file.metadata().ok()?.len() != entry.size {
                return None;
            }
            let mut hash = Sha256::new().ok()?;
            loop {
                if cancel.load(Ordering::Acquire) {
                    return None;
                }
                let count = file.read(&mut chunk).ok()?;
                if count == 0 {
                    break;
                }
                hash.update(&chunk[..count]).ok()?;
            }
            let digest = hash.finish().ok()?;
            let expected = entry.sha256.as_bytes();
            if expected.len() != 64
                || !digest
                    .iter()
                    .zip(expected.chunks_exact(2))
                    .all(|(&n, hex)| {
                        let digits = b"0123456789abcdef";
                        hex == [digits[(n >> 4) as usize], digits[(n & 15) as usize]]
                    })
            {
                return None;
            }
            files.push(file);
        }
        Some(Self { exe, _files: files })
    }
}

// Called from the settings page's background task, never from paint. Checking
// the installation must not create an inference session or defeat cold start.
pub fn backend() -> Backend {
    if Package::open(&AtomicBool::new(false)).is_some() {
        Backend::Paddle
    } else {
        Backend::Windows
    }
}
