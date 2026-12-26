//! Durable receipt shared by normal finalization and recovery. Identity of the
//! staged file survives a same-volume rename, including a crash before indexing.
use super::*;
use super::recovery::{
    prepare_recoverable_wav, read_session_info, session_video, unique_recovered_path,
};
#[cfg(test)]
mod tests;
use serde::{Deserialize, Serialize};
use std::os::windows::{fs::MetadataExt, io::AsRawHandle};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, GetFileInformationByHandle,
    MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};

pub(super) const RECEIPT: &str = "publication-v1.json";
const MAX_RECEIPT: u64 = 16 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Stamp {
    volume: u32,
    index: u64,
    created: u64,
    written: u64,
    bytes: u64,
}

impl Stamp {
    pub(super) fn same_file(self, other: Self) -> bool {
        (self.volume, self.index, self.created) == (other.volume, other.index, other.created)
    }

    // Windows may inherit a recently deleted namesake's creation time on
    // rename. Keep the file ID, volume, size and last write checks intact.
    pub(super) fn moved_to(self, found: Self) -> bool {
        found == Self { created: found.created, ..self }
    }
}

pub(super) fn stamp(path: &Path) -> io::Result<Stamp> {
    if fs::symlink_metadata(path)?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let value = opened_stamp(&fs::File::open(path)?)?;
    if value.bytes == 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(value)
}

pub(super) fn opened_stamp(file: &fs::File) -> io::Result<Stamp> {
    let meta = file.metadata()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    if !meta.is_file() || index == 0 || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Stamp {
        volume: info.dwVolumeSerialNumber,
        index,
        created: meta.creation_time(),
        written: meta.last_write_time(),
        bytes: meta.len(),
    })
}

pub(super) fn atomic_write(path: &Path, bytes: &[u8], replace: bool) -> io::Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", projects::unique_id(&[])));
    let mut file = fs::File::create_new(&tmp)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        let from: Vec<u16> = tmp.as_os_str().encode_wide().chain([0]).collect();
        let to: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let flags = MOVEFILE_WRITE_THROUGH
            | if replace {
                MOVEFILE_REPLACE_EXISTING
            } else {
                0
            };
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), flags) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Issue {
    Failed,
    Pending,
    Conflict,
}

impl From<io::Error> for Issue {
    fn from(_: io::Error) -> Self {
        Self::Failed
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Ticket {
    pub id: String,
    pub recovery: bool,
    pub interrupted: bool,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers_ms: Vec<u64>,
    pub mode: String,
    #[serde(default)]
    pub application: bool,
    pub width: u32,
    pub height: u32,
    pub mixed: u8,
    destination: String,
    webm: bool,
    attempt: u32,
    video: Stamp,
    wav: [Option<Stamp>; 2],
    // Written before moving any output. An absent stamp means muxing has
    // not committed a result yet, so only then may recovery run FFmpeg.
    ready: Option<Stamp>,
}

impl Ticket {
    fn new(session: &Path, target: &Path, captured: u8, recovery: bool) -> Result<Self, Issue> {
        let (video, extension) = session_video(session).ok_or(Issue::Failed)?;
        let (_, _, mode, width, height, application) = read_session_info(session);
        let mut wav = [None, None];
        for (i, name) in tracks::RAW.iter().enumerate() {
            let path = session.join(name);
            if captured & (1 << i) != 0 && path.try_exists()? && !partials::unfinished(session, i) {
                let meta = fs::metadata(&path)?;
                if meta.len() > 44 {
                    wav[i] = Some(stamp(&path)?);
                }
            }
        }
        Ok(Self {
            id: projects::unique_id(&[]),
            recovery,
            interrupted: false,
            duration_ms: 0,
            markers_ms: if recovery {
                markers::recover(session)
            } else {
                Vec::new()
            },
            application: application && mode == "window",
            mode,
            width,
            height,
            mixed: 0,
            destination: target
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or(Issue::Failed)?
                .into(),
            webm: extension == "webm",
            attempt: 0,
            video: stamp(&video)?,
            wav,
            ready: None,
        })
    }

    pub fn captured(&self) -> u8 {
        u8::from(self.wav[0].is_some()) | (u8::from(self.wav[1].is_some()) << 1)
    }

    fn video(&self, session: &Path) -> PathBuf {
        session.join(if self.webm {
            LEGACY_VIDEO_PART_NAME
        } else {
            VIDEO_PART_NAME
        })
    }

    fn staged(&self, session: &Path) -> PathBuf {
        if self.recovery {
            session.join(format!(
                "{}-{}.{}",
                self.id,
                self.attempt,
                if self.webm { "webm" } else { "mp4" }
            ))
        } else if self.ready == Some(self.video) {
            self.video(session)
        } else {
            session.join("completed.mp4")
        }
    }

    fn save(&self, session: &Path, replace: bool) -> Result<(), Issue> {
        let bytes = serde_json::to_vec(self).map_err(|_| Issue::Failed)?;
        atomic_write(&session.join(RECEIPT), &bytes, replace)?;
        Ok(())
    }

    fn resume(session: &Path, dir: &Path) -> Result<Self, Issue> {
        let path = session.join(RECEIPT);
        if !path.try_exists()? {
            let (_, ext) = session_video(session).ok_or(Issue::Failed)?;
            let stem = session
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or(Issue::Failed)?;
            let destination = unique_recovered_path(dir, stem, ext);
            let ticket = Self::new(session, &destination, 3, true)?;
            ticket.save(session, false)?;
            return Ok(ticket);
        }
        Self::read(&path)
    }

    fn read(path: &Path) -> Result<Self, Issue> {
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take(MAX_RECEIPT + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_RECEIPT {
            return Err(Issue::Conflict);
        }
        let ticket: Self = serde_json::from_slice(&bytes).map_err(|_| Issue::Conflict)?;
        // Never accept a directory, relative traversal or alternate stream from disk.
        let dest = &ticket.destination;
        if !markers::valid(&ticket.markers_ms)
            || !ticket.id.starts_with("rec-")
            || ticket.id.len() > 80
            || !ticket.id[4..]
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || b == b'-')
            || dest.contains(['/', '\\', ':', '\0'])
            || !dest.ends_with(if ticket.webm { ".webm" } else { ".mp4" })
            || ticket.mixed & !ticket.captured() != 0
            || (!ticket.recovery && ticket.ready.is_none())
        {
            return Err(Issue::Conflict);
        }
        Ok(ticket)
    }

    // After a crash, re-check the exact staged object. A same-named file, even
    // one with the expected size, must not be adopted or overwritten.
    fn publish(&self, session: &Path, dir: &Path) -> Result<PathBuf, Issue> {
        let stamp_ready = self.ready.ok_or(Issue::Failed)?;
        let dest = dir.join(&self.destination);
        let staged = self.staged(session);
        if dest.try_exists()? {
            if staged.try_exists()? {
                return Err(Issue::Conflict);
            }
        } else {
            if !staged.try_exists()? || stamp(&staged)? != stamp_ready {
                return Err(Issue::Conflict);
            }
            if !publish_media(&staged, &dest) {
                return Err(if dest.try_exists()? {
                    Issue::Conflict
                } else {
                    Issue::Failed
                });
            }
        }
        let found = stamp(&dest).map_err(|_| Issue::Conflict)?;
        if !stamp_ready.moved_to(found) {
            return Err(Issue::Conflict);
        }
        Ok(dest)
    }
}

struct Waves {
    paths: [Option<PathBuf>; 2],
    temporary: Vec<PathBuf>,
}

impl Drop for Waves {
    fn drop(&mut self) {
        for path in &self.temporary {
            let _ = fs::remove_file(path);
        }
    }
}

impl Waves {
    fn open(ticket: &Ticket, session: &Path) -> Result<Self, Issue> {
        let mut waves = Self {
            paths: [None, None],
            temporary: Vec::new(),
        };
        for (i, expected) in ticket.wav.iter().enumerate() {
            let Some(expected) = expected else { continue };
            let path = session.join(tracks::RAW[i]);
            match stamp(&path) {
                Ok(found) if found != *expected => return Err(Issue::Conflict),
                Err(_) => continue,
                Ok(_) => {}
            }
            if let Some((ready, is_copy)) = prepare_recoverable_wav(session, &path) {
                if is_copy {
                    waves.temporary.push(ready.clone());
                }
                waves.paths[i] = Some(ready);
            }
        }
        Ok(waves)
    }

    fn mux(&self, ticket: &mut Ticket, session: &Path, ffmpeg: &Path) -> Result<(), Issue> {
        let video = ticket.video(session);
        // A crash before sealing the mux result may leave a partial file.
        // Its identity was never committed, so leave it untouched.
        if ticket.staged(session).try_exists()? {
            ticket.attempt = ticket.attempt.checked_add(1).ok_or(Issue::Conflict)?;
            ticket.save(session, true)?;
        }
        let output = ticket.staged(session);
        let (system, mic, ..) = read_session_info(session);
        let tracks: Vec<_> = self
            .paths
            .iter()
            .zip([
                (system, audio::Source::System),
                (mic, audio::Source::Microphone),
            ])
            .filter_map(|(path, (gain, source))| {
                Some(audio::MixTrack {
                    path: path.clone()?,
                    gain,
                    source,
                })
            })
            .collect();
        if output.try_exists()? {
            return Err(Issue::Conflict);
        }
        let mut mask = 0;
        if !tracks.is_empty() && audio::mux(ffmpeg, &video, &tracks, &output) {
            mask = tracks.iter().fold(0, |mask, t| mask | t.source.bit());
        } else if tracks.len() > 1 {
            for track in &tracks {
                if audio::mux(ffmpeg, &video, std::slice::from_ref(track), &output) {
                    mask = track.source.bit();
                    break;
                }
            }
        }
        if mask == 0 && !remux_video(ffmpeg, &video, &output) {
            let _ = fs::remove_file(&output);
            return Err(Issue::Failed);
        }
        ticket.mixed = mask;
        ticket.ready = Some(stamp(&output)?);
        if let Err(error) = ticket.save(session, true) {
            let _ = fs::remove_file(output);
            return Err(error);
        }
        Ok(())
    }
}

// Reading the workbench never starts recovery or creates a receipt.
pub(super) fn pending_ticket(session: &Path, id: &str) -> bool {
    Ticket::read(&session.join(RECEIPT)).is_ok_and(|t| t.id == id)
}

pub(super) fn published_output(session: &Path, dir: &Path) -> Option<PathBuf> {
    let ticket = Ticket::read(&session.join(RECEIPT)).ok()?;
    let dest = dir.join(&ticket.destination);
    (stamp(&dest).ok()? == ticket.ready?).then_some(dest)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Completion {
    pub indexed: bool,
    pub incomplete: bool,
    pub marked: bool,
}

fn finish(
    ticket: &Ticket,
    session: &Path,
    dir: &Path,
    waves: &Waves,
    data_root: Option<&Path>,
    register: impl FnOnce(&Ticket, &Path, &Path, &tracks::Retained) -> Result<(), &'static str>,
) -> Result<Completion, Issue> {
    let output = ticket.publish(session, dir)?;
    let track_dir = data_root.map(|root| root.join("RecordingTracks").join(&ticket.id));
    let sizes = ticket.wav.map(|s| s.map_or(0, |s| s.bytes));
    let retained = tracks::retain(track_dir.as_deref(), &waves.paths, sizes);
    let incomplete = retained.incomplete();
    let indexed = register(ticket, session, &output, &retained).is_ok();
    let marked = indexed
        && !incomplete
        && atomic_write(
            &session.join(RECOVERED_MARKER),
            output.to_string_lossy().as_bytes(),
            false,
        )
        .is_ok();
    if marked && !ticket.recovery {
        // Never recursively remove a directory re-opened from a recovery log.
        // Delete only our verified native capture inputs. Keep recovered originals.
        for (i, expected) in ticket.wav.iter().enumerate() {
            let path = session.join(tracks::RAW[i]);
            if expected.is_some() && stamp(&path).ok() == *expected {
                let _ = fs::remove_file(path);
            }
        }
        let video = ticket.video(session);
        if stamp(&video).ok() == Some(ticket.video) {
            let _ = fs::remove_file(video);
        }
        markers::remove_completed(session, &ticket.markers_ms, ticket.duration_ms);
        let _ = fs::remove_file(session.join(META_NAME));
        if fs::remove_file(session.join(RECEIPT)).is_ok() && session_video(session).is_none() {
            let _ = fs::remove_file(session.join(RECOVERED_MARKER));
            let _ = fs::remove_dir(session);
        }
    }
    Ok(Completion {
        indexed,
        incomplete,
        marked,
    })
}

pub(super) fn live(
    session: &Path,
    ready: &Path,
    output: &Path,
    captured: u8,
    mixed: u8,
    elapsed: Duration,
    interrupted: bool,
    mode: &str,
    application: bool,
    width: u32,
    height: u32,
    markers_ms: Vec<u64>,
) -> Result<Completion, Issue> {
    let mut ticket = Ticket::new(session, output, captured, false)?;
    ticket.duration_ms = elapsed.as_millis().min(u64::MAX as u128) as u64;
    ticket.markers_ms = markers_ms;
    ticket.interrupted = interrupted;
    ticket.mode = mode.into();
    ticket.application = application;
    ticket.width = width;
    ticket.height = height;
    ticket.mixed = mixed;
    ticket.ready = Some(stamp(ready)?);
    ticket.save(session, false)?;
    let waves = Waves::open(&ticket, session)?;
    finish(
        &ticket,
        session,
        output.parent().ok_or(Issue::Failed)?,
        &waves,
        crate::settings::data_root().ok().as_deref(),
        projects::register,
    )
}

pub(super) fn resume(session: &Path, dir: &Path) -> Result<(), Issue> {
    resume_with(
        session,
        dir,
        crate::settings::data_root().ok().as_deref(),
        projects::register,
    )
}

fn resume_with(
    session: &Path,
    dir: &Path,
    data_root: Option<&Path>,
    register: impl FnOnce(&Ticket, &Path, &Path, &tracks::Retained) -> Result<(), &'static str>,
) -> Result<(), Issue> {
    if session.join(RECOVERED_MARKER).is_file() {
        return Ok(());
    }
    let mut ticket = Ticket::resume(session, dir)?;
    if ticket.ready != Some(ticket.video) && stamp(&ticket.video(session))? != ticket.video {
        return Err(Issue::Conflict);
    }
    let waves = Waves::open(&ticket, session)?;
    if ticket.ready.is_none() {
        if dir.join(&ticket.destination).try_exists()? {
            return Err(Issue::Conflict);
        }
        let ffmpeg = projects::media_ffmpeg().map_err(|_| Issue::Failed)?;
        waves.mux(&mut ticket, session, &ffmpeg)?;
    }
    let result = finish(&ticket, session, dir, &waves, data_root, register)?;
    if result.marked {
        Ok(())
    } else {
        Err(Issue::Pending)
    }
}
