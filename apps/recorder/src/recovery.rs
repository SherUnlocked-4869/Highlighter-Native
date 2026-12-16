//! Recovery for the lab's FFmpeg WebM files. Scan only direct children of
//! Segment, advancing by declared lengths. Payload bytes are never searched
//! for markers. Re-scan after a crash instead of trusting stale journal data.
use super::{ffmpeg, playback, verify};
use std::{
    fs::{self, File},
    io::{self, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::Stdio,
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

pub fn restore(path: &str, submitted: Option<u32>) -> io::Result<u32> {
    let input = Path::new(path);
    if input.file_name().and_then(|n| n.to_str()) != Some("capture.webm") {
        return Err(io::Error::other("expected original capture.webm"));
    }
    let restored = input.with_file_name("restored.webm");
    if restored.try_exists()? {
        return Err(io::Error::other("restored.webm already exists"));
    }
    let mut source = File::open(input)?;
    let size = source.metadata()?.len();
    let mut scan = Scan::default();
    scan.advance(&mut BufReader::new(&mut source), size)?;
    if scan.complete == 0 {
        return Err(io::Error::other("no complete WebM cluster"));
    }
    // A gracefully closed muxer may have appended a complete Cue index
    // after the final cluster. Preserve it when the Segment is complete.
    let prefix = if scan.segment_end == Some(size) {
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
    let mut remux = ffmpeg()
        .args([
            "-protocol_whitelist",
            "pipe",
            "-f",
            "matroska",
            "-i",
            "pipe:0",
            "-map",
            "0:v:0",
            "-map",
            "0:a:0",
            "-c",
            "copy",
            tmp,
        ])
        .stdin(Stdio::piped())
        .spawn()?;
    let mut pipe = remux.stdin.take().unwrap();
    let written = io::copy(&mut source.take(prefix), &mut pipe);
    drop(pipe);
    let status = remux.wait()?;
    if written? != prefix || !status.success() {
        return Err(io::Error::other("repair failed"));
    }
    verify(tmp)?;
    let recovered = playback::verified_prefix(tmp)?;
    if submitted.is_some_and(|n| recovered > n) {
        return Err(io::Error::other("extra decoded frames"));
    }
    // Publish only a fully decoded candidate, with no overwrite even when
    // another repair races us. An interrupted attempt never replaces input.
    File::options().write(true).open(&candidate.0)?.sync_all()?;
    fs::hard_link(&candidate.0, restored)?;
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
}
