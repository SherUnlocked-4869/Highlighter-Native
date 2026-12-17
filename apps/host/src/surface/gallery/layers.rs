//! Private, unsafe-to-copy PNG chunk immediately before IEND. The history
//! writer publishes pixels and editor state in one rename. An editable copy
//! owns a sealed base in V1. Neither it nor the layers go to exports.
use super::*;
use crate::{preferences::Blob, sha256::Sha256};
use std::cell::RefCell;
use std::io::{Seek, SeekFrom};

const NAME: [u8; 4] = *b"hnED";
const MAGIC: [u8; 8] = *b"HNEDIT01";
const IEND: [u8; 12] = *b"\0\0\0\0IEND\xaeB\x60\x82";
pub(crate) const MAX_LAYERS: usize = 6 * 1024 * 1024;
const MAX_PACKED_BASE: usize = 8 * 1024 * 1024;
const MAX_BASE: usize = 32 * 1024 * 1024;
const MAX_SEALED: usize = MAX_LAYERS + MAX_PACKED_BASE + 64 * 1024;
const MAX_PNG: u64 = 140 * 1024 * 1024;

pub(super) fn digest(data: &[u8]) -> Option<[u8; 32]> {
    let mut hash = Sha256::new().ok()?;
    hash.update(data).ok()?;
    hash.finish().ok()
}

// Only non-redacted, editable copies may ask for the immutable editor DIB.
// Keep one bounded snapshot off the UI thread, never an HWND or GDI object.
pub(in crate::surface) struct Base {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) pixels: Vec<u8>,
}

impl Base {
    fn len(width: u32, height: u32) -> Option<usize> {
        let bytes = width.checked_mul(height)?.checked_mul(4)? as usize;
        (1..=MAX_BASE).contains(&bytes).then_some(bytes)
    }

    pub(in crate::surface) fn capture(c: &crate::surface::Canvas) -> Option<Self> {
        use windows_sys::Win32::Graphics::Gdi::{DIBSECTION, GdiFlush, GetObjectW};
        let a = c.selection;
        let (width, height) = (a.w as u32, a.h as u32);
        let len = Self::len(width, height)?;
        let mut section = DIBSECTION::default();
        let size = size_of::<DIBSECTION>() as i32;
        unsafe {
            if (a.x, a.y) != (0, 0)
                || GdiFlush() == 0
                || GetObjectW(c.bmp, size, (&raw mut section).cast()) != size
                || section.dsBm.bmBits.is_null()
                || section.dsBm.bmWidth != a.w
                || section.dsBm.bmWidthBytes != a.w * 4
                || section.dsBm.bmHeight.unsigned_abs() != height
                || section.dsBmih.biBitCount != 32
            {
                return None;
            }
            let pixels = std::slice::from_raw_parts(section.dsBm.bmBits.cast::<u8>(), len).to_vec();
            Some(Self {
                width,
                height,
                pixels,
            })
        }
    }

    pub(super) fn pack(self, expected: [u8; 32]) -> io::Result<Option<Vec<u8>>> {
        if digest(&self.pixels) != Some(expected) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut header = self.width.to_le_bytes().to_vec();
        header.extend(self.height.to_le_bytes());
        let mut packed = flate2::write::ZlibEncoder::new(header, flate2::Compression::fast());
        for block in self.pixels.chunks(65536) {
            packed.write_all(block)?;
            if packed.get_ref().len() > MAX_PACKED_BASE {
                return Ok(None);
            }
        }
        let bytes = packed.finish()?;
        Ok((bytes.len() <= MAX_PACKED_BASE).then_some(bytes))
    }

    fn unpack(bytes: &[u8]) -> io::Result<Self> {
        let invalid = io::ErrorKind::InvalidData;
        if !(9..=MAX_PACKED_BASE).contains(&bytes.len()) {
            return Err(invalid.into());
        }
        let width = u32::from_le_bytes(bytes[..4].try_into().unwrap());
        let height = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        let n = Self::len(width, height).ok_or(invalid)?;
        let mut pixels = Vec::with_capacity(n);
        flate2::read::ZlibDecoder::new(&bytes[8..])
            .take(n as u64 + 1)
            .read_to_end(&mut pixels)?;
        if pixels.len() != n {
            return Err(invalid.into());
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }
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
    pub embedded: Option<&'a [u8]>,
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
            let mut plain = self.pixels.to_vec();
            if let Some(data) = self.embedded {
                plain.extend((data.len() as u32).to_le_bytes());
                plain.extend_from_slice(data);
            }
            let mut encoder = flate2::write::ZlibEncoder::new(plain, flate2::Compression::fast());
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
    pub embedded: Option<Base>,
}

pub(super) fn read(head: &Item) -> io::Result<Option<Restored>> {
    let invalid = io::ErrorKind::InvalidData;
    if head.version == 1 && head.source != Source::History {
        return Ok(None);
    }
    if head.bytes > MAX_PNG {
        return Err(invalid.into());
    }
    let mut file = fs::File::open(head.original().ok_or(invalid)?)?;
    let Some(t) = trailer(&mut file)? else {
        return Ok(None);
    };
    let anchor = if head.version == 1 && t.anchor == 1 {
        head.clone()
    } else {
        let index = head
            .previous
            .iter()
            .position(|a| a.version == t.anchor)
            .ok_or(invalid)?;
        head.preview_at(index).ok_or(invalid)?
    };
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
    let mut body = &plain.data()[32..];
    let embedded = if head.version == 1 {
        let size = u32::from_le_bytes(body.get(..4).ok_or(invalid)?.try_into().unwrap()) as usize;
        let base = Base::unpack(body.get(4..4 + size).ok_or(invalid)?)?;
        body = &body[4 + size..];
        Some(base)
    } else {
        None
    };
    let mut layers = Vec::new();
    flate2::read::ZlibDecoder::new(body)
        .take(MAX_LAYERS as u64 + 1)
        .read_to_end(&mut layers)?;
    if !(1..=MAX_LAYERS).contains(&layers.len()) {
        return Err(invalid.into());
    }
    let embedded = if head.version > 1 && anchor.version == 1 && anchor.source == Source::History {
        // Later revisions refer only to this copy's V1. A degraded V1 may
        // also have been edited as a flat image, so require the same digest.
        read(&anchor)
            .ok()
            .flatten()
            .filter(|saved| saved.pixels == pixels)
            .and_then(|saved| saved.embedded)
    } else {
        embedded
    };
    Ok(Some(Restored {
        anchor,
        pixels,
        layers,
        embedded,
    }))
}
