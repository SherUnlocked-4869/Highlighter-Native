use super::*;

// Synthetic QR v1-L byte payloads "A" and "B". One 21-bit integer per row.
const A: [u32; 21] = [
    0x1fcb7f, 0x104e41, 0x175b5d, 0x174a5d, 0x17455d, 0x104141, 0x1fd57f, 0x1b00, 0x1dfec4,
    0x161046, 0xbcd11, 0xb1844, 0x6d155, 0x12aa, 0x1fd6ef, 0x105fb8, 0x175aed, 0x174c46, 0x175911,
    0x105046, 0x1fdd57,
];
const B: [u32; 21] = [
    0x1fdf7f, 0x105541, 0x17505d, 0x175e5d, 0x17415d, 0x105a41, 0x1fd57f, 0xf00, 0x19ca2f,
    0x10372b, 0x2527c, 0x1730d5, 0xafdc7, 0x1dc7, 0x1fcd82, 0x105b2a, 0x17567f, 0x174b2b, 0x17467c,
    0x1054d4, 0x1fddc5,
];

fn poster(data: &[([u32; 21], bool)], step: usize) -> (u32, u32, Vec<u8>) {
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

fn scan(data: &[([u32; 21], bool)], step: usize) -> QrScan {
    let (w, h, bgra) = poster(data, step);
    QrScan::read(w, h, &bgra, &AtomicBool::new(false)).unwrap()
}

#[test]
fn first_scan_enumerates_both_polarities_and_same_payload_at_two_positions() {
    for (left, right, invert) in [(A, B, false), (B, A, false), (A, B, true), (A, A, false)] {
        let (w, h, frame) = poster(&[(left, false), (right, invert)], 10);
        let start = std::time::Instant::now();
        let result = QrScan::read(w, h, &frame, &AtomicBool::new(false)).unwrap();
        let first = start.elapsed();
        assert_eq!(result.codes.len(), 2);
        assert_eq!(result.codes[0].text, if left == A { "A" } else { "B" });
        assert_eq!(result.codes[1].text, if right == A { "A" } else { "B" });
        assert!(result.codes[0].bounds[2] < 320 && result.codes[1].bounds[0] > 320);
        assert_ne!(result.location(0), result.location(1));
        assert!(result.can_continue());
        let before = result.codes.clone();
        let enhanced = std::time::Instant::now();
        let result = result.more(&AtomicBool::new(false)).unwrap();
        eprintln!(
            "Synthetic {w}x{h} / inverted={invert}: initial {first:?}, extra {:?}",
            enhanced.elapsed()
        );
        assert_eq!(result.codes, before);
        assert!(!result.can_continue() && result.gray.is_none());
    }
}

#[test]
fn large_input_restores_coordinates_and_conflicting_variants_cannot_act() {
    let mut result = scan(&[(A, false), (B, false)], 41);
    assert_eq!(result.codes.len(), 2);
    assert!(result.codes[1].bounds[0] > 1300);
    let mut same = result.codes[0].clone();
    same.bounds[0] += 1;
    same.text = "https://example.org/".to_owned();
    result.add(same);
    assert!(
        result.codes[0].conflict
            && result.codes[0].text.is_empty()
            && result.codes[0].link.is_none()
    );
    assert_eq!(result.codes.len(), 2);
}

#[test]
fn limit_cancel_and_invalid_images_are_explicit() {
    let result = scan(&[(A, false); 10], 6);
    assert!(result.overflow);
    assert_eq!(result.codes.len(), LIMIT);
    assert!(result.location(9).is_none());
    let (w, h, bytes) = poster(&[(A, false)], 4);
    assert!(QrScan::read(w, h, &bytes, &AtomicBool::new(true)).is_none());
    assert!(QrScan::read(w, h, &bytes[1..], &AtomicBool::new(false)).is_none());
    assert!(
        scan(&[(A, false)], 4)
            .more(&AtomicBool::new(true))
            .is_none()
    );
    assert_eq!(crate::decode_qr(w, h, &bytes), Some(("A".to_owned(), None)));
    let (w, h, bytes) = poster(&[(A, false), (B, false)], 4);
    assert_eq!(crate::decode_qr(w, h, &bytes), None);
}

#[test]
fn only_explicit_web_addresses_can_be_opened_and_contact_contents_start_hidden() {
    let code = |s: &str| QrCode::from_text(s.into(), [0, 0, 10, 10]).unwrap();
    for s in [
        "example.org",
        "file:///c:/foo",
        "https:example.com",
        "https://me@example.com",
        "https://example.com/\u{202e}x",
        "app:launch",
        "http://example.org/\nfoo",
    ] {
        assert!(code(s).link.is_none(), "{s}");
    }
    for s in [
        "WiFi:T:WPA;S:demo;;",
        "MECARD:N:demo;",
        "BEGIN:VCARD",
        "otpauth://demo",
    ] {
        assert!(code(s).sensitive && code(s).link.is_none());
    }
    assert_eq!(
        code("https://example.com").link.as_deref(),
        Some("https://example.com/")
    );
    assert!(QrCode::from_text("content\0".into(), [1, 2, 3, 4]).is_none());
}
