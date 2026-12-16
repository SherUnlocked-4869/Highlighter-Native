//! Recovery for the lab's FFmpeg WebM files. Scan only direct children of
//! Segment, advancing by declared lengths. Payload bytes are never searched
//! for markers. Re-scan after a crash instead of trusting stale journal data.
use super::{ffmpeg, playback, verify};
use std::{
    fs::{self, File},
    io::{self, BufReader, Read, Seek, SeekFrom, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const EBML: u64 = 0x1a45dfa3;
const SEGMENT: u64 = 0x18538067;
const CLUSTER: u64 = 0x1f43b675;

// Element IDs retain the leading marker, lengths do not. A split header or
// incomplete payload is normal while FFmpeg is still writing a cluster.
fn vint(reader: &mut impl Read, id: bool) -> io::Result<(u64, bool)> {
    let mut byte = [0];
    reader.read_exact(&mut byte)?;
    let more = byte[0].leading_zeros();
    if more >= if id { 4 } else { 8 } {
        return Err(io::Error::other("invalid EBML header"));
    }
    let mut value = u64::from(if id {
        byte[0]
    } else {
        byte[0] ^ (0x80 >> more)
    });
    for _ in 0..more {
        reader.read_exact(&mut byte)?;
        value = (value << 8) | u64::from(byte[0]);
    }
    Ok((value, !id && value == (1u64 << (7 * (more + 1))) - 1))
}

#[derive(Default)]
struct Scan {
    offset: u64,
    segment_end: Option<u64>,
    clusters: u64,
    complete: u64,
}

impl Scan {
    fn advance(&mut self, reader: &mut (impl Read + Seek), available: u64) -> io::Result<()> {
        if available < self.offset {
            return Err(io::Error::other("recording shrank"));
        }
        reader.seek(SeekFrom::Start(self.offset))?;
        while self.offset < available {
            let header = vint(reader, true)
                .and_then(|(id, _)| vint(reader, false).map(|(len, unknown)| (id, len, unknown)));
            let (id, len, unknown) = match header {
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
                result => result?,
            };
            let start = reader.stream_position()?;
            let end = start
                .checked_add(len)
                .ok_or(io::Error::other("EBML length overflow"))?;
            if self.segment_end.is_none() && self.offset != 0 {
                if id != SEGMENT {
                    return Err(io::Error::other("expected WebM Segment"));
                }
                self.segment_end = Some(if unknown { u64::MAX } else { end });
                self.offset = start;
                continue;
            }
            if unknown
                || (self.offset == 0 && id != EBML)
                || self.segment_end.is_some_and(|limit| end > limit)
            {
                return Err(io::Error::other("unexpected WebM layout"));
            }
            if end > available {
                break;
            }
            if id == CLUSTER && len > 0 {
                self.clusters += 1;
                self.complete = end;
            }
            self.offset = end;
            reader.seek_relative(len as i64)?;
        }
        Ok(())
    }
}

pub struct Journal {
    file: File,
    scan: Scan,
}
impl Journal {
    pub fn create(root: &str) -> io::Result<Self> {
        let mut file = File::create_new(Path::new(root).join("checkpoints.csv"))?;
        writeln!(file, "submitted_frames,complete_clusters,prefix_bytes")?;
        Ok(Self {
            file,
            scan: Scan::default(),
        })
    }
    pub fn checkpoint(&mut self, path: &str, submitted: u32) -> io::Result<()> {
        let source = match File::open(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            result => result?,
        };
        let available = source.metadata()?.len();
        let last = self.scan.complete;
        self.scan.advance(&mut BufReader::new(source), available)?;
        if self.scan.complete != last {
            writeln!(
                self.file,
                "{submitted},{},{}",
                self.scan.clusters, self.scan.complete
            )?;
        }
        Ok(())
    }
}

// A failed attempt owns only this new subdirectory. Never unlink an existing
// recording, an older result, or another process's staging area.
struct Candidate(PathBuf);
impl Candidate {
    fn new(input: &Path) -> io::Result<Self> {
        let dir = input.with_file_name(format!("checking-{}", std::process::id()));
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

fn check_tracks(expected: &[u8], actual: &[u8]) -> io::Result<()> {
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

pub fn restore(path: &str, submitted: Option<u32>) -> io::Result<u32> {
    let input = Path::new(path);
    if input.file_name().and_then(|n| n.to_str()) != Some("capture.webm") {
        return Err(io::Error::other("expected original capture.webm"));
    }
    let restored = input.with_file_name("restored.webm");
    if restored.try_exists()? {
        return Err(io::Error::other("restored.webm already exists"));
    }
    // A checkpoint may inspect a live recording. Repair must instead keep
    // the same closed-for-writing source from the first scan to publication.
    let mut source = File::options().read(true).share_mode(0).open(input)?;
    let size = source.metadata()?.len();
    let mut scan = Scan::default();
    scan.advance(&mut BufReader::new(&mut source), size)?;
    if scan.complete == 0 {
        return Err(io::Error::other("no complete WebM cluster"));
    }
    // A gracefully closed muxer may have appended a complete Cue index
    // after the final cluster. Preserve it when the Segment is complete.
    let prefix = if scan.segment_end == Some(size) && scan.offset == size {
        size
    } else {
        scan.complete
    };
    println!(
        "clusters={} source_bytes={size} prefix_bytes={}",
        scan.clusters, prefix
    );
    source.rewind()?;
    let candidate = Candidate::new(input)?;
    let tmp = candidate
        .0
        .to_str()
        .ok_or(io::Error::other("invalid candidate path"))?;
    // Fork the demuxed tracks into a hash sink in the same FFmpeg pass.
    // Only these two fixed-size digests go to stdout while we feed stdin.
    let mut command = ffmpeg();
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
    let mut remux = hash_tracks(&mut command).spawn()?;
    let mut pipe = remux.stdin.take().unwrap();
    let written = io::copy(&mut Read::take(&mut source, prefix), &mut pipe);
    drop(pipe);
    let original = remux.wait_with_output()?;
    if written? != prefix || !original.status.success() {
        return Err(io::Error::other("repair failed"));
    }
    let repaired = hash_tracks(ffmpeg().args(["-xerror", "-i", tmp]))
        .spawn()?
        .wait_with_output()?;
    if !repaired.status.success() {
        return Err(io::Error::other("cannot read repaired packets"));
    }
    check_tracks(&original.stdout, &repaired.stdout)?;
    verify(tmp)?;
    let recovered = playback::verified_prefix(tmp)?;
    if submitted.is_some_and(|n| recovered > n) {
        return Err(io::Error::other("extra decoded frames"));
    }
    // Publish only a fully decoded candidate, with no overwrite even when
    // another repair races us. An interrupted attempt never replaces input.
    File::options().write(true).open(&candidate.0)?.sync_all()?;
    fs::hard_link(&candidate.0, restored)?;
    drop(source);
    Ok(recovered)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    const HEADER: &[u8] = &[0x1a, 0x45, 0xdf, 0xa3, 0x80, 0x18, 0x53, 0x80, 0x67, 0xff];
    const BLOCK: &[u8] = &[0x1f, 0x43, 0xb6, 0x75, 0x85, 0x1f, 0x43, 0xb6, 0x75, 0x81];
    #[test]
    fn check_only_complete_clusters_and_resume_after_partial_header() {
        let file = [HEADER, BLOCK, BLOCK].concat();
        let mut scan = Scan::default();
        for i in 0..=file.len() {
            scan.advance(&mut Cursor::new(&file[..i]), i as u64)
                .unwrap();
            let count = i.saturating_sub(HEADER.len()) / BLOCK.len();
            assert_eq!(scan.clusters, count as u64);
            assert_eq!(
                scan.complete,
                if count == 0 {
                    0
                } else {
                    (HEADER.len() + count * BLOCK.len()) as u64
                }
            );
        }
        assert!(scan.advance(&mut Cursor::new(&file), 4).is_err());
    }
    #[test]
    fn reject_unknown_cluster_size_or_non_webm() {
        let mut src = [HEADER, BLOCK].concat();
        src[HEADER.len() + 4] = 0xff;
        assert!(
            Scan::default()
                .advance(&mut Cursor::new(&src), src.len() as u64)
                .is_err()
        );
        assert!(
            Scan::default()
                .advance(&mut Cursor::new(b"junk!"), 5)
                .is_err()
        );
    }

    #[test]
    fn guard_rejects_changed_or_empty_audio() {
        let tracks = format!("0,v,SHA256={}\n1,a,SHA256=", "a".repeat(64));
        let before = format!("{tracks}{}\n", "b".repeat(64));
        let changed = format!("{tracks}{}\n", "c".repeat(64));
        let empty =
            format!("{tracks}e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\n");
        assert!(check_tracks(before.as_bytes(), changed.as_bytes()).is_err());
        assert!(check_tracks(empty.as_bytes(), empty.as_bytes()).is_err());
    }

    #[test]
    #[ignore = "requires FFmpeg and ffprobe on PATH"]
    fn guard_restores_only_closed_recordings() -> io::Result<()> {
        use crate::{FPS, HEIGHT, WIDTH, encoder};
        use windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION;

        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                for name in ["capture.webm", "restored.webm"] {
                    let _ = fs::remove_file(self.0.join(name));
                }
                let _ = fs::remove_dir(&self.0);
            }
        }
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../.tmp-record-guard-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let fixture = Fixture(dir);
        let input = fixture.0.join("capture.webm");
        let output = fixture.0.join("restored.webm");
        let path = input.to_str().unwrap();

        // Emit the chart's counter directly in memory. No desktop or sound devices.
        let mut child = encoder(1).arg(&input).spawn()?;
        let mut pipe = child.stdin.take().unwrap();
        let mut pixels = vec![0; (WIDTH * HEIGHT * 4) as usize];
        let feed = (0..FPS).try_for_each(|frame| {
            for bit in 0..24 {
                for y in 280..296 {
                    let start = ((y * WIDTH + 40 + bit * 20) * 4) as usize;
                    pixels[start..start + 64].fill(if frame & (1 << bit) == 0 { 0 } else { 255 });
                }
            }
            pipe.write_all(&pixels)
        });
        drop(pipe);
        let status = child.wait()?;
        feed?;
        assert!(status.success());

        let mut bytes = fs::read(&input)?;
        let mut scan = Scan::default();
        scan.advance(&mut Cursor::new(&bytes), bytes.len() as u64)?;
        assert!(scan.clusters > 1);
        bytes.truncate(scan.complete as usize - 1);
        let writer = File::options().write(true).open(&input)?;
        writer.set_len(bytes.len() as u64)?;
        let locked = restore(path, None).unwrap_err();
        assert_eq!(locked.raw_os_error(), Some(ERROR_SHARING_VIOLATION as i32));
        assert!(!output.try_exists()?);
        drop(writer);
        let frames = restore(path, Some(FPS))?;
        assert!((1..=FPS).contains(&frames));
        assert!(output.is_file());
        assert_eq!(fs::read(input)?, bytes);
        println!("recovered_frames={frames} original_unchanged=true");
        Ok(())
    }
}
