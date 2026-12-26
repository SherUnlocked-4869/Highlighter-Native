//! An audio worker owns a private spool until it closes cleanly. Only finalized
//! stems are eligible for automatic mixing. A failed spool can be copied to a
//! standalone WAV once, even if the video has already been published.
use super::{
    audio::Source,
    publication::{self, Stamp},
    *,
};
use serde::{Deserialize, Serialize};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, FILE_SHARE_READ};

pub(super) const SPOOL: [&str; 2] = ["system.capture.wav", "mic.capture.wav"];
const CLAIM: [&str; 2] = ["system.capture.json", "mic.capture.json"];
const PARTS: &str = "PartialAudio";
#[cfg(test)]
mod tests;

#[derive(Serialize, Deserialize)]
struct Claim {
    owner: Stamp,
    source: u8,
    #[serde(default)]
    application: bool,
    stem: String,
    // The staged copy's file identity survives a same-volume move. If the
    // process dies after publishing it, retry acknowledges that exact object.
    ready: Option<Stamp>,
}

fn save_claim(path: &Path, claim: &Claim, replace: bool) -> io::Result<()> {
    publication::atomic_write(path, &serde_json::to_vec(claim)?, replace)
}

pub(super) struct Input {
    pub file: fs::File,
    path: PathBuf,
    owner: Stamp,
    index: usize,
}

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

impl Input {
    pub fn start(session: &Path, source: Source) -> io::Result<Self> {
        let index = usize::from(source.bit() - 1);
        let path = session.join(SPOOL[index]);
        let stem = session
            .file_name()
            .and_then(|v| v.to_str())
            .ok_or_else(invalid)?;
        let file = fs::OpenOptions::new()
            .write(true)
            .read(true)
            .create_new(true)
            .share_mode(FILE_SHARE_READ)
            .open(&path)?;
        let owner = publication::opened_stamp(&file)?;
        save_claim(
            &session.join(CLAIM[index]),
            &Claim {
                owner,
                source: source.bit(),
                application: source == Source::Application,
                stem: stem.to_owned(),
                ready: None,
            },
            false,
        )?;
        Ok(Self {
            file,
            path,
            owner,
            index,
        })
    }

    // Do not accept a success flag without checking the recorded object too.
    pub fn complete(self) -> io::Result<PathBuf> {
        let path = self.path;
        let session = path.parent().ok_or_else(invalid)?;
        let raw = session.join(tracks::RAW[self.index]);
        tracks::valid_wav(&path)?;
        let expected = publication::opened_stamp(&self.file)?;
        if !self.owner.same_file(expected) {
            return Err(invalid());
        }
        drop(self.file);
        let source = publication::stamp(&path)?;
        if !self.owner.same_file(source)
            || !publish_media(&path, &raw)
            || !source.moved_to(publication::stamp(&raw)?)
        {
            return Err(invalid());
        }
        let _ = fs::remove_file(session.join(CLAIM[self.index]));
        Ok(raw)
    }
}

pub(super) fn unfinished(session: &Path, index: usize) -> bool {
    session.join(SPOOL[index]).try_exists().unwrap_or(true)
}

pub(super) fn pending(session: &Path) -> bool {
    (0..2).any(|i| session.join(CLAIM[i]).is_file() && session.join(SPOOL[i]).is_file())
}

#[derive(Default, Debug, PartialEq, Eq)]
pub(super) struct Report {
    pub saved: u8,
    pub rejected: u8,
    pub pending: u8,
}

pub(super) fn rescue(session: &Path) -> Report {
    let mut result = Report::default();
    for (index, name) in CLAIM.iter().enumerate() {
        let marker = session.join(name);
        if !marker.is_file() || !unfinished(session, index) {
            continue;
        }
        let bit = 1 << index;
        match rescue_one(session, &marker, index) {
            Ok(true) => result.saved |= bit,
            Ok(false) => result.rejected |= bit,
            Err(_) => result.pending |= bit,
        }
    }
    result
}

fn plain(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(invalid());
    }
    Ok(())
}

fn valid_session_name(stem: &str) -> bool {
    // The output and the staging directory can each acquire their own
    // numeric suffix if another take has already claimed the name.
    let mut fields = stem.split('-');
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    stem.len() <= 64
        && fields.next() == Some("录屏")
        && fields.next().is_some_and(|s| s.len() == 8 && digits(s))
        && fields.next().is_some_and(|s| s.len() == 6 && digits(s))
        && fields.all(digits)
}

fn rescue_one(session: &Path, marker: &Path, index: usize) -> io::Result<bool> {
    let parent = session.parent().ok_or_else(invalid)?;
    let dir = parent.parent().ok_or_else(invalid)?;
    for item in [parent, session, marker] {
        plain(item)?;
    }
    let mut json = Vec::new();
    fs::File::open(marker)?.take(2049).read_to_end(&mut json)?;
    if json.len() > 2048 {
        return Err(invalid());
    }
    let mut claim: Claim = serde_json::from_slice(&json).map_err(|_| invalid())?;
    if claim.source != 1 << index || !valid_session_name(&claim.stem) {
        return Err(invalid());
    }
    let input = session.join(SPOOL[index]);
    plain(&input)?;
    // Keep other writers and replacement attempts out until the copy has
    // been validated and published. Do not edit the failed input in place.
    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&input)?;
    if !claim.owner.same_file(publication::opened_stamp(&locked)?) {
        return Err(invalid());
    }
    let wave = match tracks::inspect_wav(&input, true) {
        Ok(wave) => wave,
        Err(e) if e.kind() == io::ErrorKind::InvalidData => {
            // Nothing playable. Keep the original for manual inspection but
            // do not offer perpetual automatic retries on an invalid header.
            fs::remove_file(marker)?;
            return Ok(false);
        }
        Err(e) => return Err(e),
    };
    let folder = dir.join(PARTS);
    if !folder.try_exists()? {
        fs::create_dir(&folder)?;
    }
    plain(&folder)?;
    let tag = if index == 0 && claim.application { "application" } else { ["system", "mic"][index] };
    let dest = folder.join(format!(
        "{}-partial-{tag}-{}ms.wav",
        claim.stem, wave.duration_ms
    ));
    if dest.try_exists()? {
        let existing = publication::stamp(&dest)?;
        if !claim
            .ready
            .is_some_and(|expected| expected.moved_to(existing))
        {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
    } else {
        let copy = recovery::copy_wave(session, &input, &wave)?;
        let publish = (|| {
            let expected = publication::stamp(&copy)?;
            claim.ready = Some(expected);
            save_claim(marker, &claim, true)?;
            if !publish_media(&copy, &dest) || !expected.moved_to(publication::stamp(&dest)?) {
                return Err(invalid());
            }
            Ok(())
        })();
        if publish.is_err() {
            let _ = fs::remove_file(&copy);
        }
        publish?;
    }
    fs::remove_file(marker)?;
    Ok(true)
}
