//! Pending session discovery, safe recovery inputs and host recovery replies.
//! Actual publishing and idempotent retries share the publication module.
use super::*;
use std::io::{Seek, SeekFrom};

fn recovered_file_name(stem: &str, suffix: u32, extension: &str) -> String {
    if suffix <= 1 {
        format!("{stem}-recovered.{extension}")
    } else {
        format!("{stem}-recovered-{suffix}.{extension}")
    }
}

pub(super) fn read_session_info(session_dir: &Path) -> (u32, u32, String, u32, u32) {
    let mut system = 100u32;
    let mut microphone = 100u32;
    let mut mode = String::new();
    let mut width = 0u32;
    let mut height = 0u32;
    let mut text = String::new();
    if fs::File::open(session_dir.join(META_NAME))
        .and_then(|file| file.take(8192).read_to_string(&mut text))
        .is_ok()
    {
        for line in text.lines() {
            if let Some(value) = line
                .strip_prefix("system_gain=")
                .and_then(|value| value.trim().parse::<u32>().ok())
            {
                system = value.clamp(1, 200);
            } else if let Some(value) = line
                .strip_prefix("microphone_gain=")
                .and_then(|value| value.trim().parse::<u32>().ok())
            {
                microphone = value.clamp(1, 200);
            } else if let Some(value) = line.strip_prefix("mode=") {
                let value = value.trim();
                if crate::settings::recording::MODES.contains(&value) {
                    mode = value.to_owned();
                }
            } else if let Some(value) = line
                .strip_prefix("width=")
                .and_then(|value| value.trim().parse::<u32>().ok())
            {
                width = value;
            } else if let Some(value) = line
                .strip_prefix("height=")
                .and_then(|value| value.trim().parse::<u32>().ok())
            {
                height = value;
            }
        }
    }
    (system, microphone, mode, width, height)
}
// Recovery copies the original video stream. Keep old VP8 sessions in WebM
// even if their metadata was never written or is incomplete.
pub(super) fn session_video(dir: &Path) -> Option<(PathBuf, &'static str)> {
    for (name, extension) in [(VIDEO_PART_NAME, "mp4"), (LEGACY_VIDEO_PART_NAME, "webm")] {
        let path = dir.join(name);
        if path.metadata().is_ok_and(|m| m.is_file() && m.len() > 0) {
            return Some((path, extension));
        }
    }
    None
}
pub(super) fn pending_sessions_in(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut sessions = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if !entry.file_type().is_ok_and(|ty| ty.is_dir()) || path.join(RECOVERED_MARKER).is_file() {
            continue;
        }
        if path.join(publication::RECEIPT).is_file() || session_video(&path).is_some() {
            sessions.push(path);
        }
    }
    sessions.sort();
    sessions
}
/// Number of interrupted recording sessions that still await recovery. The
/// workbench only calls this while no recording is active so `.recording`
/// holds stale material only.
pub fn recovery_pending(settings: &RecordingSettings) -> usize {
    let dir = output_dir(settings);
    pending_sessions_in(&dir.join(RECOVERY_DIR)).len()
        + pending_sessions_in(&dir.join(RECORDING_TMP_DIR)).len()
}
pub(super) fn unique_recovered_path(dir: &Path, stem: &str, extension: &str) -> PathBuf {
    let mut suffix = 1u32;
    let mut path = dir.join(recovered_file_name(stem, suffix, extension));
    while path.exists() {
        suffix += 1;
        path = dir.join(recovered_file_name(stem, suffix, extension));
    }
    path
}

/// A WAV header written before a crash still has zero RIFF/data sizes. Use
/// the original file when its sizes are valid, otherwise copy it inside the
/// session folder with repaired sizes so the source material stays untouched.
pub(super) fn prepare_recoverable_wav(
    session_dir: &Path,
    source: &Path,
) -> Option<(PathBuf, bool)> {
    let mut file = fs::File::open(source).ok()?;
    let file_len = file.metadata().ok()?.len();
    if file_len <= 44 || file_len > u64::from(u32::MAX) + 8 {
        return None;
    }
    let mut header = vec![0u8; file_len.min(4096) as usize];
    file.read_exact(&mut header).ok()?;
    if header.len() < 12 || &header[..4] != b"RIFF" || &header[8..12] != b"WAVE" {
        return None;
    }
    let mut pos = 12usize;
    let mut data_size_pos = None;
    let mut data_start = None;
    while pos + 8 <= header.len() {
        let id = &header[pos..pos + 4];
        let size = u32::from_le_bytes(header[pos + 4..pos + 8].try_into().ok()?) as usize;
        if id == b"data" {
            data_size_pos = Some((pos + 4) as u64);
            data_start = Some((pos + 8) as u64);
            break;
        }
        let next = pos
            .checked_add(8)?
            .checked_add(size)?
            .checked_add(size & 1)?;
        if next <= pos || next > header.len() {
            break;
        }
        pos = next;
    }
    let data_size_pos = data_size_pos?;
    let data_start = data_start?;
    if file_len <= data_start {
        return None;
    }
    let actual_data = (file_len - data_start).min(u64::from(u32::MAX)) as u32;
    let actual_riff = file_len.saturating_sub(8).min(u64::from(u32::MAX)) as u32;
    let stored_riff = u32::from_le_bytes(header[4..8].try_into().ok()?);
    let stored_data = u32::from_le_bytes(
        header[data_size_pos as usize..data_size_pos as usize + 4]
            .try_into()
            .ok()?,
    );
    if stored_riff == actual_riff && stored_data == actual_data {
        return Some((source.to_path_buf(), false));
    }
    // A zero is the unfinished native writer's placeholder. Never bless a
    // truncated, previously finalized WAV by shrinking non-zero lengths.
    if (stored_riff != 0 && stored_riff != actual_riff)
        || (stored_data != 0 && stored_data != actual_data)
    {
        return None;
    }
    let copy_path = session_dir.join(format!("repair-{}.wav", projects::unique_id(&[])));
    let mut out = fs::File::create_new(&copy_path).ok()?;
    let result = (|| -> io::Result<()> {
        file.seek(SeekFrom::Start(0))?;
        if io::copy(&mut file, &mut out)? != file_len {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        out.seek(SeekFrom::Start(4))?;
        out.write_all(&actual_riff.to_le_bytes())?;
        out.seek(SeekFrom::Start(data_size_pos))?;
        out.write_all(&actual_data.to_le_bytes())?;
        out.flush()
    })();
    drop(out);
    if result.is_err() {
        let _ = fs::remove_file(copy_path);
        return None;
    }
    Some((copy_path, true))
}

// Requests are serialized on the host window thread. The four independent
// counters fit into the existing x64 command response, even after the workbench
// has been hidden and reopened.
pub const RECOVERY_BUSY: usize = 1;
pub const RECOVERY_DONE: usize = 2;
const RECOVERY_FAILED: usize = 3;
const RECOVERY_IDLE: usize = 4;
static RECOVERY: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(RECOVERY_IDLE);
pub(crate) fn recovery_status() -> usize {
    RECOVERY.load(Ordering::Acquire)
}

pub(crate) fn begin_recovery() -> bool {
    if crate::setup_exit::exiting() {
        return false;
    }
    if recovery_status() == RECOVERY_BUSY {
        return true;
    }
    if status().active() {
        return false;
    }
    RECOVERY.store(RECOVERY_BUSY, Ordering::Release);
    let worker = thread::Builder::new()
        .name("highlighter-recover".into())
        .spawn(|| {
            let result = recover().unwrap_or(RECOVERY_FAILED);
            RECOVERY.store(result, Ordering::Release);
        });
    if worker.is_err() {
        RECOVERY.store(RECOVERY_FAILED, Ordering::Release);
        return false;
    }
    true
}

/// Recover interrupted session material into new MP4 or legacy WebM files without
/// overwriting the source material. Only the host calls this while idle.
fn recover() -> Result<usize, &'static str> {
    if status().active() {
        return Err("已有录制正在进行");
    }
    let settings = RecordingSettings::load();
    let dir = output_dir(&settings);
    let mut sessions = pending_sessions_in(&dir.join(RECOVERY_DIR));
    sessions.extend(pending_sessions_in(&dir.join(RECORDING_TMP_DIR)));
    Ok(recovery_reply(
        sessions
            .into_iter()
            .map(|session| publication::resume(&session, &dir)),
    ))
}

// Match the workbench decoder. Exhausting one byte must not change a
// neighbouring counter or stop recovery of the remaining sessions.
fn recovery_reply(results: impl IntoIterator<Item = Result<(), publication::Issue>>) -> usize {
    let mut counts = [0u8; 4];
    for result in results {
        let slot = match result {
            Ok(()) => 0,
            Err(publication::Issue::Failed) => 1,
            Err(publication::Issue::Pending) => 2,
            Err(publication::Issue::Conflict) => 3,
        };
        counts[slot] = counts[slot].saturating_add(1);
    }
    RECOVERY_DONE | ((u32::from_le_bytes(counts) as usize) << 8)
}

#[cfg(test)]
#[test]
fn recovery_reply_separates_results_and_saturates_each_counter() {
    use publication::Issue::{Conflict, Failed, Pending};
    assert_eq!(recovery_reply([]), RECOVERY_DONE);
    let results = std::iter::repeat_n(Err(Failed), 256).chain([
        Err(Pending),
        Ok(()),
        Err(Conflict),
        Err(Pending),
        Err(Conflict),
        Err(Conflict),
    ]);
    assert_eq!(recovery_reply(results), 0x03_02_ff_01_02);
}

#[cfg(test)]
#[test]
fn recovered_names_keep_original_container_and_collision_suffix() {
    assert_eq!(
        recovered_file_name("录屏-20261218-120000", 1, "mp4"),
        "录屏-20261218-120000-recovered.mp4"
    );
    assert_eq!(
        recovered_file_name("录屏-20261218-120000", 2, "webm"),
        "录屏-20261218-120000-recovered-2.webm"
    );
}
