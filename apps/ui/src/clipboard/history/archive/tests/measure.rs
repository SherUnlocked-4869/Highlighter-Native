//! Measure a full archive open and one durable replacement. These fixtures
//! use the same protected files and writer receipts as the running panel.
use super::*;
use std::time::Instant;

fn row(kind: &str, i: usize) -> Content {
    match kind {
        "sparse" => Content::Text(format!("{} {i} 标有目稀", "存档文本".repeat(36))),
        "mixed" => match i % 5 {
            0 => Content::Text(format!("row {i} find me 合成内容")),
            1 => Content::Files(vec![
                format!("Z:\\demo\\file-{i}.txt"),
                format!("Z:\\find me\\second-{i}.txt"),
            ]),
            2 => Content::Text(format!("https://example.invalid/find/{i}")),
            3 => Content::Image(
                Bitmap::from_session_pixels(1, 1, vec![i as u8, (i >> 8) as u8, 9, 0]).unwrap(),
            ),
            _ => Content::Text(format!("{} {i} find me a\tb Σ ΟΣ İΩ 词", "x".repeat(168))),
        },
        "varied" => {
            let mut seed = 350u32 + i as u32;
            let mut value = String::with_capacity(512 * 3);
            for _ in 0..512 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                value.push(char::from_u32(0x4e00 + (seed >> 21)).unwrap());
            }
            Content::Text(value)
        }
        _ => unreachable!(),
    }
}

#[test]
#[ignore = "Release archive open and one replacement with generated encrypted rows"]
fn load_and_save() {
    for n in [500, 5000] {
        for kind in ["sparse", "mixed", "varied"] {
            let sample = Sample::new("summary-cost");
            let Loaded(mut h, mut writer, _) = sample.open(n);
            for i in 0..n {
                add(&mut h, row(kind, i));
                if (i + 1) % 500 == 0 {
                    save(&mut writer, &h);
                }
            }
            drop((h, writer));
            for round in 0..36 {
                let start = Instant::now();
                let Loaded(mut h, mut writer, _) = sample.open(n);
                let load = start.elapsed().as_micros();
                assert_eq!((h.len(), h.anomalies()), (n, 0));
                assert!(h.get(round + 1).is_some());
                let next = row(kind, n + round);
                let start = Instant::now();
                add(&mut h, next);
                save(&mut writer, &h);
                let write = start.elapsed().as_micros();
                assert_eq!(h.len(), n);
                assert!(h.get(round + 1).is_none());
                if round >= 4 {
                    let file = fs::metadata(sample.0.join(records::FILE)).unwrap().len();
                    let inner = Record::inner_bytes();
                    println!("storage,{n},{kind},{round},{load},{write},{file},{inner}");
                }
            }
        }
    }
}
