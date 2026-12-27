use super::*;

#[path = "poster.rs"]
mod poster;
use poster::{A, B, poster};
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
        "\u{feff}WiFi:T:WPA;S:demo;;",
        " \u{feff}\r\n\u{feff}begin:vcard\nFN:demo",
        "MECARD:N:demo;",
        "BEGIN:VCARD",
        "otpauth://demo",
    ] {
        let record = code(s);
        assert!(record.sensitive && record.link.is_none());
        assert_eq!(record.text, s);
    }
    assert_eq!(
        code("https://example.com").link.as_deref(),
        Some("https://example.com/")
    );
    assert!(QrCode::from_text("content\0".into(), [1, 2, 3, 4]).is_none());
}

#[test]
fn position_outline_uses_the_requested_rgb_pair_without_tinting_the_code() {
    let poster = scan(&[(A, false), (B, false)], 12);
    let [x, y, _, _] = poster.projected(poster.codes[0].bounds);
    let (w, _, p) = poster.location_with_outline(0, 0x0066cc, 0xffebcf).unwrap();
    let offset = |inset| ((y + inset) * w as usize + x + inset) * 4;
    let at = |inset| &p[offset(inset)..offset(inset) + 4];
    assert_eq!(at(0usize), [0xcc, 0x66, 0x00, 255]);
    assert_eq!(at(1), [0xcf, 0xeb, 0xff, 255]);
    assert_eq!(at(2), &poster.overview[offset(2)..offset(2) + 4]);
}

#[test]
fn every_thumbnail_covers_the_sensitive_position_without_modifying_the_decoder() {
    let mut poster = scan(&[(A, false), (B, false)], 12);
    let secret = poster.codes.remove(1);
    let gray = poster.gray.as_ref().unwrap().clone();
    let original = poster.overview.clone();
    let [x0, y0, x1, y1] = poster.projected(secret.bounds);
    poster.add(QrCode::from_text("\u{feff}BEGIN:VCARD".into(), secret.bounds).unwrap());
    assert_ne!(original, poster.overview);
    assert!(Arc::ptr_eq(&gray, poster.gray.as_ref().unwrap()));
    for selected in 0..=1 {
        let (width, _, pixels) = poster.location(selected).unwrap();
        let at = |x: usize, y: usize| {
            let i = (y * width as usize + x) * 4;
            &pixels[i..i + 4]
        };
        // The active outline is separate from the opaque interior.
        for y in y0 + 2..=y1 - 2 {
            for x in x0 + 2..=x1 - 2 {
                assert_eq!(at(x, y), at(x0 + 2, y0 + 2));
                assert_eq!(at(x, y)[3], 255);
            }
        }
    }
    let [l, t, r, b] = poster.projected(poster.codes[0].bounds);
    let i = (poster.size.0 * ((t + b) / 2) + (l + r) / 2) * 4;
    assert_eq!(&poster.overview[i..i + 4], &original[i..i + 4]);
}

#[test]
fn enhanced_conflicts_mask_both_offsets_and_keep_the_unmodified_previous_snapshot() {
    let mut poster = scan(&[(A, false)], 6);
    let prior = poster.clone();
    let first = poster.codes[0].bounds;
    let shifted = [first[0] + 10, first[1], first[2] + 10, first[3]];
    poster.add(QrCode::from_text("different".into(), shifted).unwrap());
    assert!(poster.codes[0].conflict);
    assert!(!prior.codes[0].conflict);
    assert!(!Arc::ptr_eq(&poster.overview, &prior.overview));
    for bounds in [first, shifted] {
        let [x0, y0, x1, y1] = poster.projected(bounds);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let i = (y * poster.size.0 + x) * 4;
                assert_eq!(&poster.overview[i..i + 4], [160, 148, 135, 255]);
            }
        }
    }
    poster.mask_position([0, 0, poster.width, poster.height]);
    assert!(
        poster
            .overview
            .as_chunks::<4>()
            .0
            .iter()
            .all(|&pixel| pixel == [160, 148, 135, 255])
    );
}
