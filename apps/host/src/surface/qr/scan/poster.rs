// Synthetic QR v1-L byte payloads "A" and "B". One 21-bit integer per row.
pub(crate) const A: [u32; 21] = [
    0x1fcb7f, 0x104e41, 0x175b5d, 0x174a5d, 0x17455d, 0x104141, 0x1fd57f, 0x1b00, 0x1dfec4,
    0x161046, 0xbcd11, 0xb1844, 0x6d155, 0x12aa, 0x1fd6ef, 0x105fb8, 0x175aed, 0x174c46, 0x175911,
    0x105046, 0x1fdd57,
];
pub(crate) const B: [u32; 21] = [
    0x1fdf7f, 0x105541, 0x17505d, 0x175e5d, 0x17415d, 0x105a41, 0x1fd57f, 0xf00, 0x19ca2f,
    0x10372b, 0x2527c, 0x1730d5, 0xafdc7, 0x1dc7, 0x1fcd82, 0x105b2a, 0x17567f, 0x174b2b, 0x17467c,
    0x1054d4, 0x1fddc5,
];

pub(crate) fn poster(data: &[([u32; 21], bool)], step: usize) -> (u32, u32, Vec<u8>) {
    let (w, h) = (data.len() * 32 * step, 32 * step);
    let mut image = vec![255; w * h * 4];
    for (i, (code, invert)) in data.iter().enumerate() {
        for y in 0..h {
            for x in 0..32 * step {
                let (u, v) = (x / step, y / step);
                let black = (5..26).contains(&u)
                    && (5..26).contains(&v)
                    && code[v - 5] & (1 << (25 - u)) != 0;
                if black != *invert {
                    let off = ((h - 1 - y) * w + i * step * 32 + x) * 4;
                    image[off..off + 3].fill(0);
                }
            }
        }
    }
    (w as u32, h as u32, image)
}
