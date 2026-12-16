//! WebM stream-copy repair shared by both recording labs. The caller holds
//! the original read lock and must validate the candidate before publishing.
use super::ffmpeg;
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

// A failed attempt owns only this new subdirectory. Never unlink an existing
// recording, an older result, or another process's staging area.
pub(super) struct Candidate(pub(super) PathBuf);
impl Candidate {
    pub(super) fn new(parent: &Path) -> io::Result<Self> {
        let dir = parent.join(format!(".tmp-remux-{}", std::process::id()));
        fs::create_dir(&dir)?;
        Ok(Self(dir.join("candidate.webm")))
    }
}
impl Drop for Candidate {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        if let Some(dir) = self.0.parent() {
            let _ = fs::remove_dir(dir);
        }
    }
}

const COPY_TRACKS: [&str; 6] = ["-map", "0:v:0", "-map", "0:a:0", "-c", "copy"];

// One line per stream, independent of clip length. Hash encoded packet
// payloads, since WebM headers, indexes and interleaving change during remux.
fn hash_tracks(command: &mut Command) -> &mut Command {
    command
        .args(COPY_TRACKS)
        .args(["-f", "streamhash", "-hash", "sha256", "pipe:1"])
        .stdout(Stdio::piped())
}

pub(super) fn check_tracks(expected: &[u8], actual: &[u8]) -> io::Result<()> {
    const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    let mut lines = std::str::from_utf8(expected)
        .map_err(io::Error::other)?
        .lines();
    for label in ["0,v,SHA256=", "1,a,SHA256="] {
        let hash = lines.next().and_then(|s| s.strip_prefix(label));
        if !hash.is_some_and(|h| {
            h.len() == 64
                && h.bytes().all(|b| b.is_ascii_hexdigit())
                && !h.eq_ignore_ascii_case(EMPTY)
        }) {
            return Err(io::Error::other(
                "missing recovery packets or invalid stream hash",
            ));
        }
    }
    if lines.next().is_some() || actual != expected {
        return Err(io::Error::other("recovered packet payload mismatch"));
    }
    Ok(())
}

pub(super) fn copy_verified(
    source: &mut File,
    prefix: u64,
    tmp: &str,
    mut command: Command,
    mut spawn: impl FnMut(&mut Command) -> io::Result<Child>,
) -> io::Result<String> {
    // Fork the demuxed tracks into a hash sink in the same FFmpeg pass.
    // Only these two fixed-size digests go to stdout while we feed stdin.
    command
        .args([
            "-protocol_whitelist",
            "pipe",
            "-f",
            "matroska",
            "-i",
            "pipe:0",
        ])
        .args(COPY_TRACKS)
        .arg(tmp)
        .stdin(Stdio::piped());
    let mut remux = spawn(hash_tracks(&mut command))?;
    let mut pipe = remux.stdin.take().unwrap();
    let written = io::copy(&mut source.take(prefix), &mut pipe);
    drop(pipe);
    let original = remux.wait_with_output()?;
    if written? != prefix || !original.status.success() {
        return Err(io::Error::other("repair failed"));
    }
    let repaired = spawn(hash_tracks(ffmpeg().args([
        "-xerror",
        "-protocol_whitelist",
        "file",
        "-f",
        "matroska",
        "-i",
        tmp,
    ])))?
    .wait_with_output()?;
    if !repaired.status.success() {
        return Err(io::Error::other("cannot read repaired packets"));
    }
    check_tracks(&original.stdout, &repaired.stdout)?;
    String::from_utf8(original.stdout).map_err(io::Error::other)
}
