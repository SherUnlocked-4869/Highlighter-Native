//! Optional compression *inside* the existing per-generation DPAPI envelope.
//! The only other plaintext allocation is bounded by the same row limits.
use super::{bad, io};
use zeroize::Zeroizing;

const TAG: &[u8; 8] = b"HLNZSM01";
const HEADER: usize = TAG.len() + 4;
const MIN_BYTES: usize = 16 * 1024;

pub(super) fn compress(bytes: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    if bytes.len() < MIN_BYTES {
        return None;
    }
    let size = u32::try_from(bytes.len()).ok()?;
    // Small, high-entropy tables can cost more to load when compressed.
    // Require a 2:1 reduction there. Larger tables need only save 5%.
    let capacity = if bytes.len() < 256 * 1024 {
        bytes.len() / 2
    } else {
        bytes.len() - bytes.len() / 20
    };
    let mut packed = Zeroizing::new(vec![0u8; capacity]);
    packed[..TAG.len()].copy_from_slice(TAG);
    packed[TAG.len()..HEADER].copy_from_slice(&size.to_le_bytes());
    let used = zstd::bulk::compress_to_buffer(bytes, &mut packed[HEADER..], 1).ok()?;
    packed.truncate(HEADER + used);
    Some(packed)
}

pub(super) fn expand(data: &[u8], limit: usize) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    let Some(packed) = data.strip_prefix(TAG) else {
        return Ok(None);
    };
    let (size, payload) = packed.split_at_checked(4).ok_or_else(bad)?;
    let size = u32::from_le_bytes(size.try_into().unwrap()) as usize;
    if !(MIN_BYTES..=limit).contains(&size) || data.len() >= size {
        return Err(bad());
    }
    let mut raw = Zeroizing::new(vec![0; size]);
    if zstd::bulk::decompress_to_buffer(payload, &mut raw)? != size {
        return Err(bad());
    }
    Ok(Some(raw))
}

#[test]
fn exact_sizes_bounded_decompression_and_legacy_fallback() {
    assert!(compress(b"tiny").is_none());
    assert!(expand(b"HLNSUM02", 128).unwrap().is_none());
    let raw = vec![7u8; MIN_BYTES * 2];
    let mut packed = compress(&raw).unwrap();
    assert_eq!(&**expand(&packed, raw.len()).unwrap().unwrap(), &raw);
    assert!(expand(&packed, raw.len() - 1).is_err());
    assert!(expand(&packed[..packed.len() - 1], raw.len()).is_err());
    packed[TAG.len()..HEADER].copy_from_slice(&(MIN_BYTES as u32).to_le_bytes());
    assert!(expand(&packed, raw.len()).is_err());
    packed[TAG.len()..HEADER].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(expand(&packed, raw.len()).is_err());
}
