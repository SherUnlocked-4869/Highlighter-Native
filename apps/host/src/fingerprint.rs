//! Stable non-cryptographic identifiers used in existing local file formats.
//! Keep the exact seeds, byte order and output width across upgrades.
const OFFSET: u64 = 0xcbf29ce484222325;

fn step(state: u64, byte: u8) -> u64 {
    (state ^ u64::from(byte)).wrapping_mul(0x100000001b3)
}

pub(crate) fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().copied().fold(OFFSET, step)
}

pub(crate) fn paired(bytes: impl IntoIterator<Item = u8>) -> String {
    let mut hi = OFFSET;
    let mut lo = 0x84222325cbf29ce4;
    for byte in bytes {
        hi = step(hi, byte);
        lo = step(lo, byte.rotate_left(1));
    }
    format!("{hi:016x}{lo:016x}")
}

#[test]
fn existing_version_cursor_and_identifier_values_are_stable() {
    assert_eq!(fnv1a(b"model|1|0.5||2|2026-01-01"), 0xc56c86fe8dabfb98);
    assert_eq!(paired([0, 1, 128, 255]), "462fde7f9a592b832779343dcca9cbaa");
    assert_eq!(
        crate::usage::details::stable_id("project", "合成目录"),
        "38448e65c2f9e17488587ef46e9fae5e"
    );
}
