//! Selection result transport and opt-in local history. Only the tray process
//! accesses files. Restoring a result never starts an inference request.
use super::{Conversation, Tool, configured, toolbar};
use crate::preferences::Blob;
use crate::preferences;
use platform_win::session::{Ack, MAX_TRANSCRIPT};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU8, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

const KEY: &str = "SaveSelectionConversations";
const KEEP: usize = 20;
const SEALED_LIMIT: u64 = MAX_TRANSCRIPT as u64 + 8192;
static DISK: Mutex<()> = Mutex::new(());
// The tray menu only needs an existence flag. Scan at most once per session.
const UNKNOWN: u8 = 0;
const EMPTY: u8 = 1;
const PRESENT: u8 = 2;
static SAVED: AtomicU8 = AtomicU8::new(UNKNOWN);
static RECENT: Mutex<Option<Vec<u8>>> = Mutex::new(None);

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    id: String,
    feature: String,
    label: String,
    provider_id: String,
    address: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    request_path: String,
    protocol: String,
    model: String,
    source: String,
    first: String,
    pairs: Vec<(String, String)>,
}

pub fn new_id() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format!(
        "{:032x}",
        now.as_nanos() ^ ((std::process::id() as u128) << 64)
    )
}

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn encode(
    id: &str,
    route: &Conversation,
    source: &str,
    turns: &[(String, String)],
    question: Option<&str>,
    answer: &str,
) -> Option<Vec<u8>> {
    if answer.trim().is_empty()
        || !valid_id(id)
        || turns.iter().map(|(q, a)| q.len() + a.len()).sum::<usize>() + answer.len()
            > MAX_TRANSCRIPT
    {
        return None;
    }
    let (first, pairs) = if let Some(q) = question {
        let (initial, history) = turns.split_first()?;
        let mut pairs = history.to_vec();
        pairs.push((q.into(), answer.into()));
        (initial.1.clone(), pairs)
    } else {
        (answer.into(), Vec::new())
    };
    let data = serde_json::to_vec(&Record {
        id: id.into(),
        feature: route.feature.clone(),
        label: route.label.clone(),
        provider_id: route.provider_id.clone(),
        address: route.address.clone(),
        request_path: route.request_path.clone(),
        protocol: route.protocol.clone(),
        model: route.model.clone(),
        source: source.into(),
        first,
        pairs,
    })
    .ok()?;
    (data.len() <= MAX_TRANSCRIPT).then_some(data)
}

fn decode(data: &[u8]) -> Option<Record> {
    if data.len() > MAX_TRANSCRIPT {
        return None;
    }
    let r: Record = serde_json::from_slice(data).ok()?;
    let content = |v: &str, limit| !v.trim().is_empty() && v.encode_utf16().count() <= limit;
    let answer = |v: &str| v.len() <= 1024 * 1024 && !v.trim().is_empty();
    if !valid_id(&r.id)
        || !content(
            &r.source,
            if r.feature == "toolbar:explain" {
                platform_win::session::EXPLAIN_UNITS
            } else {
                4096
            },
        )
        || !content(&r.label, 64)
        || r.feature.len() > 256
        || r.provider_id.len() > 512
        || r.protocol.len() > 128
        || r.address.len() > 2048
        || r.request_path.len() > 512
        || r.model.len() > 1024
        || !answer(&r.first)
        || r.pairs.len() > 20
        || r.pairs.iter().any(|(q, a)| !content(q, 2000) || !answer(a))
    {
        return None;
    }
    Some(r)
}

pub struct Replay {
    pub id: String,
    pub route: Conversation,
    pub source: String,
    pub first: String,
    pub pairs: Vec<(String, String)>,
}

pub fn replay(data: &[u8]) -> Option<Replay> {
    let r = decode(data)?;
    let tool = match r.feature.as_str() {
        "toolbar:translate" => Some(Tool::Translate),
        "toolbar:explain" => Some(Tool::Explain),
        feature => toolbar().ok().and_then(|settings| {
            settings
                .custom
                .iter()
                .find(|a| a.enabled && a.feature() == feature)
                .and_then(|a| Tool::custom(a.slot))
        }),
    };
    // Resolve the permanent action ID, not its old (possibly reused) slot.
    // A different target must never receive the restored conversation.
    let mut route = tool
        .and_then(configured)
        .filter(|c| {
            c.feature == r.feature
                && c.provider_id == r.provider_id
                && c.address == r.address
                && c.request_path == r.request_path
                && c.protocol == r.protocol
                && c.model == r.model
        })
        .unwrap_or_else(|| Conversation {
            tool: tool.unwrap_or(Tool::Custom0),
            label: String::new(),
            feature: r.feature,
            disabled: Some("原功能或模型配置已变更，仅可查看和复制。请重新划词开始新对话"),
            limit: 0,
            provider_id: r.provider_id,
            address: r.address,
            request_path: r.request_path,
            model: r.model,
            protocol: r.protocol,
        });
    route.label = r.label;
    Some(Replay {
        id: r.id,
        route,
        source: r.source,
        first: r.first,
        pairs: r.pairs,
    })
}

pub fn enabled() -> bool {
    preferences::get(KEY) == Some(1)
}

fn directory(create: bool) -> io::Result<PathBuf> {
    let mut path = crate::settings::data_root()?;
    for root in [true, false] {
        if !root {
            path.push("Conversations-v1");
        }
        if create {
            match fs::create_dir(&path) {
                Ok(()) => (),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e),
            }
        }
        let meta = fs::symlink_metadata(&path)?;
        if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    Ok(path)
}

fn entries(dir: &Path, pending: bool) -> io::Result<Vec<(SystemTime, PathBuf)>> {
    let mut files = Vec::new();
    for item in fs::read_dir(dir)? {
        let item = item?;
        let path = item.path();
        if !path
            .file_stem()
            .and_then(|v| v.to_str())
            .is_some_and(valid_id)
            || !matches!(path.extension().and_then(|v| v.to_str()), Some("hln"))
                && !(pending && path.extension().is_some_and(|v| v == "pending"))
        {
            continue;
        }
        let meta = item.metadata()?;
        if meta.is_file() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
            files.push((meta.modified()?, path));
        }
    }
    files.sort_unstable_by(|a, b| b.cmp(a));
    Ok(files)
}

fn purge() -> io::Result<()> {
    let dir = match directory(false) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        other => other?,
    };
    let mut failed = false;
    for (_, path) in entries(&dir, true)? {
        failed |= fs::remove_file(path).is_err();
    }
    if failed {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

pub(crate) fn toggle(on: bool) -> isize {
    // Never wait behind encryption on the tray message thread.
    let Ok(_lock) = DISK.try_lock() else {
        return 0;
    };
    if on && !enabled() && purge().is_err() {
        return 2;
    }
    if !preferences::set(KEY, on as u32) {
        return 0;
    }
    SAVED.store(EMPTY, Ordering::Release);
    if !on && purge().is_err() {
        return 2;
    }
    1
}

fn save(id: &str, data: &[u8]) -> io::Result<()> {
    if !enabled() {
        return Ok(());
    }
    let sealed = Blob::transform(data, true)?;
    let _lock = DISK.lock().unwrap_or_else(|e| e.into_inner());
    if !enabled() {
        return Ok(());
    }
    let dir = directory(true)?;
    let temp = dir.join(format!("{}.pending", new_id()));
    let path = dir.join(format!("{id}.hln"));
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = out.write_all(sealed.data()).and_then(|_| out.sync_all());
    drop(out);
    if let Err(e) = result.and_then(|_| fs::rename(&temp, &path)) {
        let _ = fs::remove_file(&temp);
        return Err(e);
    }
    SAVED.store(PRESENT, Ordering::Release);
    let mut count = 0;
    for (_, older) in entries(&dir, true)? {
        if older.extension().is_some_and(|v| v == "hln") {
            count += 1;
            if count <= KEEP {
                continue;
            }
        }
        fs::remove_file(older)?;
    }
    Ok(())
}

fn load(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(SEALED_LIMIT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > SEALED_LIMIT {
        return None;
    }
    let blob = Blob::transform(&bytes, false).ok()?;
    let r = decode(blob.data())?;
    if path.file_stem()?.to_str()? != r.id {
        return None;
    }
    Some(blob.data().to_vec())
}

pub(crate) fn available() -> bool {
    if RECENT.lock().is_ok_and(|r| r.is_some()) {
        return true;
    }
    if SAVED.load(Ordering::Acquire) == UNKNOWN {
        let present = enabled()
            && directory(false)
                .and_then(|d| entries(&d, false))
                .is_ok_and(|v| !v.is_empty());
        let _ = SAVED.compare_exchange(
            UNKNOWN,
            if present { PRESENT } else { EMPTY },
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }
    SAVED.load(Ordering::Acquire) == PRESENT
}

pub(crate) fn latest() -> Option<Vec<u8>> {
    if enabled()
        && let Ok(dir) = directory(false)
        && let Ok(files) = entries(&dir, false)
        && let Some(data) = files.iter().take(KEEP).find_map(|(_, path)| load(path))
        && enabled()
    {
        return Some(data);
    }
    RECENT.lock().ok()?.clone()
}

pub(crate) fn clear_recent() {
    if let Ok(mut old) = RECENT.lock() {
        *old = None;
    }
}

pub(crate) fn receive(pipe: &mut platform_win::session::Pipe, mut last: Option<Vec<u8>>) {
    while let Ok(data) = pipe.read_transcript() {
        if data.is_empty() {
            if let Some(data) = last
                && let Ok(mut old) = RECENT.lock()
            {
                *old = Some(data);
            }
            return;
        }
        let status = if let Some(record) = decode(&data) {
            let saved = save(&record.id, &data);
            last = Some(data);
            if saved.is_ok() {
                Ack::Stored
            } else {
                Ack::Busy
            }
        } else {
            Ack::Rejected
        };
        if pipe.respond(status).is_err() {
            return;
        }
    }
}
