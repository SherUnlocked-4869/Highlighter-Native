//! Shared incremental WebM prefix scan for checkpoints and failed lab sessions.
use std::io::{self, Read, Seek, SeekFrom};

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
pub(super) struct Scan {
    pub(super) offset: u64,
    pub(super) segment_end: Option<u64>,
    pub(super) clusters: u64,
    pub(super) complete: u64,
}

impl Scan {
    pub(super) fn advance(
        &mut self,
        reader: &mut (impl Read + Seek),
        available: u64,
    ) -> io::Result<()> {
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
