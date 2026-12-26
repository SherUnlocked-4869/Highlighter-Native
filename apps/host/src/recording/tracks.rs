//! A mixed stream and its editable WAVs have different lifetimes. Never infer
//! the stream layout from the subset of files that happens to be accessible.
use super::*;
use std::os::windows::fs::MetadataExt;
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

#[cfg(test)]
mod tests;

pub(super) const CONFIRM: &str = "分轨不完整，原混音可能包含已静音的声音，请确认后再使用";
const BOTH: u8 = AUDIO_TRACK_SYSTEM | AUDIO_TRACK_MIC;
pub(super) const RAW: [&str; 2] = ["system.audio.wav", "mic.audio.wav"];
const STORED: [&str; 2] = ["system.wav", "mic.wav"];

impl Project {
    pub fn split_available(&self) -> bool {
        split_available(self.expected_tracks(), &self.system_track, &self.microphone_track)
    }

    pub fn has_mix(&self) -> bool {
        !self.tracks.is_empty()
    }

    pub fn expected_tracks(&self) -> u8 {
        let mask = self.tracks.iter().fold(0, |mask, name| {
            mask | match name.as_str() {
                "system" | "application" => AUDIO_TRACK_SYSTEM,
                "microphone" => AUDIO_TRACK_MIC,
                _ => 0,
            }
        });
        if mask == 0
            && self.has_mix()
            && (!self.system_track.is_empty() || !self.microphone_track.is_empty())
        {
            // An old probe may only say "audio". A lone WAV is not proof
            // that the original mix had one source.
            BOTH
        } else {
            mask
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioRoute {
    Silent,
    Split,
    Original,
    Fallback,
    Confirm,
}

fn split_available(expected: u8, system: &str, microphone: &str) -> bool {
    expected != 0 && [system, microphone].into_iter().enumerate()
        .all(|(i, path)| expected & (1 << i) == 0 || valid_wav(Path::new(path)).is_ok())
}

impl ExportAudio {
    pub fn route(&self) -> AudioRoute {
        self.route_with_split(|| split_available(
            self.expected_tracks & BOTH, &self.system_track, &self.microphone_track,
        ))
    }

    // The editor passes its background probe. Rendering media uses route() to
    // recheck both sources just before giving any path to the decoder.
    pub fn route_with_split(&self, split: impl FnOnce() -> bool) -> AudioRoute {
        let expected = self.expected_tracks & BOTH;
        let muted = u8::from(self.system_mute) | (u8::from(self.microphone_mute) << 1);
        if self.mute
            || !self.mixed_audio
            || muted == BOTH
            || (expected != 0 && expected & !muted == 0)
        {
            return AudioRoute::Silent;
        }
        if expected != 0 && split() {
            return AudioRoute::Split;
        }
        if !self.allow_original
            && (muted != 0
                || self.system_volume_percent != 100
                || self.microphone_volume_percent != 100)
        {
            return AudioRoute::Confirm;
        }
        if expected == 0 {
            AudioRoute::Original
        } else {
            AudioRoute::Fallback
        }
    }
}

// Recovery and normal publication must agree about what counts as a complete
// sample. A zero length is allowed only for our interrupted writer.
pub(super) struct Wave {
    pub bytes: u64,
    pub data_size_at: u64,
    pub data_bytes: u32,
    pub duration_ms: u64,
    pub unfinished: bool,
}

pub(super) fn valid_wav(path: &Path) -> io::Result<u64> {
    inspect_wav(path, false).map(|wave| wave.bytes)
}

pub(super) fn inspect_wav(path: &Path, interrupted: bool) -> io::Result<Wave> {
    let bad = || io::Error::from(io::ErrorKind::InvalidData);
    if !path.is_absolute()
        || fs::symlink_metadata(path)?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    {
        return Err(bad());
    }
    let mut file = fs::File::open(path)?;
    let len = file.metadata()?.len();
    if !(45..=u64::from(u32::MAX) + 8).contains(&len) {
        return Err(bad());
    }
    let mut header = [0u8; 4096];
    let head = &mut header[..(len as usize).min(4096)];
    file.read_exact(head)?;
    let size = |b: &[u8]| u32::from_le_bytes(b[..4].try_into().unwrap()) as usize;
    let riff = size(&head[4..]) as u64;
    if &head[..4] != b"RIFF" || &head[8..12] != b"WAVE" ||
        (riff + 8 != len && !(interrupted && riff == 0)) {
        return Err(bad());
    }
    let mut at = 12;
    let mut alignment = 0;
    let mut rate = 0;
    while at + 8 <= head.len() {
        let n = size(&head[at + 4..]);
        let start = at + 8;
        match &head[at..at + 4] {
            b"fmt " if n >= 16 && start + n <= head.len() => {
                let fmt = &head[start..start + n];
                let word = |i| u16::from_le_bytes([fmt[i], fmt[i + 1]]);
                let kind = match word(0) {
                    0xfffe if n >= 40 && word(16) >= 22 && usize::from(word(16)) + 18 <= n
                        && fmt[26..40] == [0,0,0,0,16,0,128,0,0,170,0,56,155,113] => word(24),
                    ordinary => ordinary,
                };
                let bits = word(14);
                if alignment != 0
                    || !matches!((kind, bits), (1, 8 | 16 | 24 | 32) | (3, 32 | 64))
                    || word(2) == 0
                    || size(&fmt[4..]) == 0
                    || size(&fmt[4..]) * usize::from(word(12)) != size(&fmt[8..])
                    || usize::from(word(2)) * usize::from(bits).div_ceil(8)
                        != usize::from(word(12))
                {
                    return Err(bad());
                }
                alignment = usize::from(word(12));
                rate = size(&fmt[8..]);
            }
            b"data" => {
                let actual = len - start as u64;
                if alignment == 0 || actual == 0 || !actual.is_multiple_of(alignment as u64)
                    || (n as u64 != actual && !(interrupted && n == 0)) {
                    return Err(bad());
                }
                return Ok(Wave {
                    bytes: len,
                    data_size_at: at as u64 + 4,
                    data_bytes: actual as u32,
                    duration_ms: (actual * 1000).div_ceil(rate as u64),
                    unfinished: riff == 0 || n == 0,
                });
            }
            _ => {}
        }
        at = start + n + (n & 1);
    }
    Err(bad())
}

#[derive(Default, Debug)]
pub(super) struct Retained {
    pub paths: [String; 2],
    pub errors: [Option<String>; 2],
    pub pending_bytes: u64,
}

impl Retained {
    pub fn incomplete(&self) -> bool {
        self.errors.iter().any(Option::is_some)
    }
}

// An interrupted attempt may have published a WAV before recording its state.
// Reuse only a verified identical copy. Never replace a different file.
fn store_one(source: &Path, dir: &Path, name: &str) -> io::Result<PathBuf> {
    let length = valid_wav(source)?;
    fs::create_dir_all(dir)?;
    let dest = dir.join(name);
    if dest.try_exists()? {
        if valid_wav(&dest)? != length {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let mut left = fs::File::open(source)?;
        let mut right = fs::File::open(&dest)?;
        let mut a = [0; 32768];
        let mut b = [0; 32768];
        loop {
            let n = left.read(&mut a)?;
            if n == 0 {
                break;
            }
            right.read_exact(&mut b[..n])?;
            if a[..n] != b[..n] {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
        }
        return Ok(dest);
    }
    copy_wav(&dest, length, &mut fs::File::open(source)?)?;
    Ok(dest)
}

fn copy_wav(dest: &Path, length: u64, input: &mut impl Read) -> io::Result<()> {
    let tmp = dest.with_extension(format!("{}.part", projects::unique_id(&[])));
    let mut out = fs::File::create_new(&tmp)?;
    let result = (|| {
        let copied = io::copy(input, &mut out)?;
        out.sync_all()?;
        drop(out);
        if copied != length || valid_wav(&tmp)? != length {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if !publish_media(&tmp, dest) {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

pub(super) fn retain(
    dir: Option<&Path>,
    sources: &[Option<PathBuf>; 2],
    sizes: [u64; 2],
) -> Retained {
    let mut result = Retained::default();
    for i in 0..2 {
        if sizes[i] == 0 {
            continue;
        }
        let saved = match (dir, sources[i].as_deref()) {
            (Some(dir), Some(path)) => store_one(path, dir, STORED[i]),
            (None, _) => Err(io::ErrorKind::PermissionDenied.into()),
            (_, None) => Err(io::ErrorKind::NotFound.into()),
        };
        match saved {
            Ok(path) => result.paths[i] = path.to_string_lossy().into_owned(),
            Err(e) => {
                result.pending_bytes = result.pending_bytes.saturating_add(sizes[i]);
                result.errors[i] = Some(format!("{:?}", e.kind()));
            }
        }
    }
    result
}
