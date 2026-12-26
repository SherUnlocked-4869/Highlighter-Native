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

pub(super) fn read_session_info(session_dir: &Path) -> (u32, u32, String, u32, u32, bool) {
    let mut system = 100u32;
    let mut microphone = 100u32;
    let mut mode = String::new();
    let mut width = 0u32;
    let mut height = 0u32;
    let mut application = false;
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
            } else if line == "application_audio=true" {
                application = true;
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
    (system, microphone, mode, width, height, application)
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
        if !entry.file_type().is_ok_and(|ty| ty.is_dir()) {
            continue;
        }
        if partials::pending(&path) || video_pending(&path) {
            sessions.push(path);
        }
    }
    sessions.sort();
    sessions
}

fn video_pending(session: &Path) -> bool {
    !session.join(RECOVERED_MARKER).is_file()
        && !session.join(ending::AUDIO_ONLY).is_file()
        && (session.join(publication::RECEIPT).is_file() || session_video(session).is_some())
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
    let wave = tracks::inspect_wav(source, true).ok()?;
    if !wave.unfinished {
        return Some((source.to_path_buf(), false));
    }
    copy_wave(session_dir, source, &wave)
        .ok()
        .map(|copy| (copy, true))
}

// A failed or truncated write never turns into an apparently playable stem.
// Finalized inputs also go through a private copy when salvaging a fragment.
pub(super) fn copy_wave(session: &Path, source: &Path, wave: &tracks::Wave) -> io::Result<PathBuf> {
    let copy_path = session.join(format!("repair-{}.wav", projects::unique_id(&[])));
    let mut out = fs::File::create_new(&copy_path)?;
    let result = (|| -> io::Result<()> {
        let file = fs::File::open(source)?;
        if io::copy(&mut file.take(wave.bytes + 1), &mut out)? != wave.bytes {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        out.seek(SeekFrom::Start(4))?;
        out.write_all(&((wave.bytes - 8) as u32).to_le_bytes())?;
        out.seek(SeekFrom::Start(wave.data_size_at))?;
        out.write_all(&wave.data_bytes.to_le_bytes())?;
        out.sync_all()?;
        if tracks::valid_wav(&copy_path)? != wave.bytes {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    })();
    drop(out);
    if let Err(error) = result {
        let _ = fs::remove_file(copy_path);
        return Err(error);
    }
    Ok(copy_path)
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
    Ok(recover_sessions(sessions, &dir))
}

pub(super) fn recover_sessions(sessions: Vec<PathBuf>, dir: &Path) -> usize {
    let (mut rescued, mut rejected, mut waiting) = (0u8, 0u8, 0u8);
    let videos = recovery_reply(sessions.into_iter().filter_map(|session| {
        let fragments = partials::rescue(&session);
        rescued = rescued.saturating_add(fragments.saved.count_ones() as u8);
        rejected = rejected.saturating_add(fragments.rejected.count_ones() as u8);
        waiting = waiting.saturating_add(fragments.pending.count_ones() as u8);
        video_pending(&session).then(|| publication::resume(&session, dir))
    }));
    videos
        | (usize::from(rescued) << 40)
        | (usize::from(rejected) << 48)
        | (usize::from(waiting.min(127)) << 56)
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
