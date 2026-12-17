//! Private, unsafe-to-copy PNG chunk immediately before IEND. The history
//! writer publishes pixels and editor state in one rename. No second image,
//! paths, undo history or editable layers go to exports or clipboard DIBs.
use super::*;
use crate::{preferences::Blob, sha256::Sha256};
use std::cell::RefCell;
use std::io::{Seek, SeekFrom};

const NAME: [u8; 4] = *b"hnED";
const MAGIC: [u8; 8] = *b"HNEDIT01";
const IEND: [u8; 12] = *b"\0\0\0\0IEND\xaeB\x60\x82";
pub(crate) const MAX_LAYERS: usize = 6 * 1024 * 1024;
const MAX_SEALED: usize = MAX_LAYERS + 64 * 1024;
const MAX_PNG: u64 = 140 * 1024 * 1024;

pub(super) fn digest(data: &[u8]) -> Option<[u8; 32]> {
    let mut hash = Sha256::new().ok()?;
    hash.update(data).ok()?;
    hash.finish().ok()
}

// The backup importer can normalize a custom HN2 namespace to HN1.
// Bind only the immutable document suffix and the two version numbers.
fn context(item: &Item, version: u32, anchor: u32, image: [u8; 32]) -> Vec<u8> {
    let mut bytes = MAGIC.to_vec();
    bytes.extend(image);
    bytes.extend(version.to_le_bytes());
    bytes.extend(anchor.to_le_bytes());
    bytes.extend_from_slice(&item.document_id().as_bytes()[item.folder.prefix.len()..]);
    bytes
}

struct Hashed<'a, W> {
    out: W,
    hash: &'a RefCell<Option<Sha256>>,
}
impl<W: Write> Write for Hashed<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.out.write(buf)?;
        if let Some(h) = self.hash.borrow_mut().as_mut() {
            h.update(&buf[..n]).map_err(io::Error::other)?;
        }
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

pub(super) struct Record<'a> {
    pub anchor: &'a Item,
    pub pixels: [u8; 32],
    pub version: u32,
    pub layers: &'a [u8],
}

impl Record<'_> {
    pub fn encode(
        &self,
        frame: (u32, u32, &[u8]),
        alpha: bool,
        top: bool,
        out: impl Write,
    ) -> io::Result<()> {
        if !(1..=MAX_LAYERS).contains(&self.layers.len()) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let hash = RefCell::new(Some(Sha256::new().map_err(io::Error::other)?));
        let output = Hashed { out, hash: &hash };
        save::encode_revision(frame, alpha, top, output, || {
            let image = hash
                .take()
                .ok_or(io::ErrorKind::InvalidData)?
                .finish()
                .map_err(io::Error::other)?;
            let base = self.anchor.version;
            let entropy = context(self.anchor, self.version, base, image);
            let mut encoder =
                flate2::write::ZlibEncoder::new(self.pixels.to_vec(), flate2::Compression::fast());
            encoder.write_all(self.layers)?;
            let sealed = Blob::with_entropy(&encoder.finish()?, true, &entropy)?;
            let size = sealed.data().len();
            if size > MAX_SEALED {
                return Err(io::ErrorKind::InvalidData.into());
            }
            // A fixed trailer lets retention find dependencies without
            // reading pixels, decrypting or decompressing any annotations.
            let mut chunk = Vec::with_capacity(size + 16);
            chunk.extend_from_slice(sealed.data());
            chunk.extend(base.to_le_bytes());
            chunk.extend((size as u32).to_le_bytes());
            chunk.extend(MAGIC);
            Ok((png::chunk::ChunkType(NAME), chunk))
        })
    }
}

struct Trailer {
    anchor: u32,
    offset: u64,
    len: usize,
}

fn trailer(file: &mut fs::File) -> io::Result<Option<Trailer>> {
    let end = file.seek(SeekFrom::End(-32))?;
    let mut tail = [0u8; 32];
    file.read_exact(&mut tail)?;
    if tail[8..16] != MAGIC {
        return Ok(None);
    }
    let anchor = u32::from_le_bytes(tail[..4].try_into().unwrap());
    let size = u32::from_le_bytes(tail[4..8].try_into().unwrap()) as usize;
    if tail[20..] != IEND || anchor == 0 || !(1..=MAX_SEALED).contains(&size) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let offset = end
        .checked_sub(size as u64 + 8)
        .ok_or(io::ErrorKind::InvalidData)?;
    Ok(Some(Trailer {
        anchor,
        offset,
        len: size + 16,
    }))
}

pub(super) fn dependency(path: &Path) -> io::Result<Option<u32>> {
    regular(path)?;
    Ok(trailer(&mut fs::File::open(path)?)?.map(|t| t.anchor))
}

// Bulk PNG export must not copy an account-bound payload. Walk chunk
// boundaries instead of trusting the trailer, so even a damaged or
// relocated private chunk is excluded. IDAT and alpha stay byte-exact.
impl Item {
    pub fn export_png(&self, dest: &mut fs::File) -> io::Result<()> {
        let invalid = io::ErrorKind::InvalidData;
        let path = self.original().ok_or(invalid)?;
        let mut source = io::BufReader::with_capacity(65536, fs::File::open(path)?);
        let mut out = io::BufWriter::with_capacity(65536, dest);
        let mut header = [0u8; 8];
        source.read_exact(&mut header)?;
        if header != *b"\x89PNG\r\n\x1a\n" {
            return Err(invalid.into());
        }
        out.write_all(&header)?;
        let mut left = self.bytes.checked_sub(8).ok_or(invalid)?;
        loop {
            source.read_exact(&mut header)?;
            let size = u64::from(u32::from_be_bytes(header[..4].try_into().unwrap()));
            left = left.checked_sub(size + 12).ok_or(invalid)?;
            let mut contents = source.by_ref().take(size + 4);
            let n = if header[4..] == NAME {
                io::copy(&mut contents, &mut io::sink())?
            } else {
                out.write_all(&header)?;
                io::copy(&mut contents, &mut out)?
            };
            if n != size + 4 {
                return Err(invalid.into());
            }
            if header[4..] == *b"IEND" {
                if size != 0 || left != 0 || self.original().is_none() {
                    return Err(invalid.into());
                }
                return out.flush();
            }
        }
    }
}

pub(super) struct Restored {
    pub anchor: Item,
    pub pixels: [u8; 32],
    pub layers: Vec<u8>,
}

pub(super) fn read(head: &Item) -> io::Result<Option<Restored>> {
    let invalid = io::ErrorKind::InvalidData;
    if head.version == 1 {
        return Ok(None);
    }
    if head.bytes > MAX_PNG {
        return Err(invalid.into());
    }
    let mut file = fs::File::open(head.original().ok_or(invalid)?)?;
    let Some(t) = trailer(&mut file)? else {
        return Ok(None);
    };
    let index = head
        .previous
        .iter()
        .position(|a| a.version == t.anchor)
        .ok_or(invalid)?;
    let anchor = head.preview_at(index).ok_or(invalid)?;
    file.rewind()?;
    let mut hash = Sha256::new().map_err(io::Error::other)?;
    let mut buf = vec![0; 65536];
    let mut remaining = t.offset as usize;
    while remaining != 0 {
        let n = remaining.min(buf.len());
        file.read_exact(&mut buf[..n])?;
        hash.update(&buf[..n]).map_err(io::Error::other)?;
        remaining -= n;
    }
    let mut data = vec![0; t.len + 12];
    file.read_exact(&mut data)?;
    let mut crc = flate2::Crc::new();
    crc.update(&data[4..8 + t.len]);
    if data[..4] != (t.len as u32).to_be_bytes()
        || data[4..8] != NAME
        || data[8 + t.len..] != crc.sum().to_be_bytes()
    {
        return Err(invalid.into());
    }
    let image = hash.finish().map_err(io::Error::other)?;
    let entropy = context(head, head.version, t.anchor, image);
    let plain = Blob::with_entropy(&data[8..8 + t.len - 16], false, &entropy)?;
    let pixels = plain.data().get(..32).ok_or(invalid)?.try_into().unwrap();
    let mut layers = Vec::new();
    flate2::read::ZlibDecoder::new(&plain.data()[32..])
        .take(MAX_LAYERS as u64 + 1)
        .read_to_end(&mut layers)?;
    if !(1..=MAX_LAYERS).contains(&layers.len()) {
        return Err(invalid.into());
    }
    Ok(Some(Restored {
        anchor,
        pixels,
        layers,
    }))
}
