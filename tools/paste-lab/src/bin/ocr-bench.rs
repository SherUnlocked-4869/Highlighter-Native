//! Offline Windows OCR only. Invocation is one fresh process, no UI or clipboard.
#[path = "ocr-bench/fixtures.rs"]
mod fixtures;
#[path = "ocr-bench/language.rs"]
mod language;
use fixtures::{Case, Image};
use std::{
    io,
    thread::sleep,
    time::{Duration, Instant},
};
use windows::{
    Graphics::Imaging::*, Media::Ocr::OcrEngine, Storage::Streams::DataWriter,
    Win32::System::WinRT::*,
};

struct Runtime;
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

fn bitmap(image: &Image) -> windows::core::Result<SoftwareBitmap> {
    let writer = DataWriter::new()?;
    writer.WriteBytes(&image.pixels)?;
    SoftwareBitmap::CreateCopyFromBuffer(
        &writer.DetachBuffer()?,
        BitmapPixelFormat::Gray8,
        image.width as _,
        image.height as _,
    )
}

fn infer(engine: &OcrEngine, bitmap: &SoftwareBitmap) -> windows::core::Result<(u128, String)> {
    let start = Instant::now();
    let text = engine.RecognizeAsync(bitmap)?.join()?.Text()?.to_string();
    Ok((start.elapsed().as_micros(), text))
}

fn score(raw: &str, expected: &str) -> (u8, u8) {
    let compact = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    (
        u8::from(raw == expected),
        u8::from(compact(raw) == compact(expected)),
    )
}
fn compare(engine: &OcrEngine, lang: &str, case: &Case, round: u32) -> windows::core::Result<()> {
    for variant in ["raw", "double", "half"] {
        sleep(Duration::from_millis(35));
        let start = Instant::now();
        let adjusted;
        let image = match variant {
            "double" => {
                adjusted = case.image.normalize_double();
                &adjusted
            }
            "half" => {
                adjusted = case.image.half();
                &adjusted
            }
            _ => &case.image,
        };
        let prepared = bitmap(image)?;
        let prep = start.elapsed().as_micros();
        let (elapsed, output) = infer(engine, &prepared)?;
        let (exact, compact) = score(&output, case.expected);
        println!(
            "case\t{round}\t{lang}\t{}\t{variant}\t{:016x}\t{prep}\t{elapsed}\t{exact}\t{compact}\t{:?}\t{output:?}",
            case.id,
            image.fingerprint(),
            case.expected
        );
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let round = match args.as_slice() {
        [mode] if mode == "--cold" => 0,
        [mode, n] if mode == "--round" && matches!(n.as_str(), "1" | "2" | "3") => {
            n.parse::<u32>()?
        }
        _ => return Err("usage: ocr-bench --cold | --round 1..3".into()),
    };
    platform_win::initialize()?;
    let sample = fixtures::fixed()?;
    let start = Instant::now();
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED)?;
    }
    let _runtime = Runtime;
    let init = start.elapsed().as_micros();
    let before = Instant::now();
    let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
    let create = before.elapsed().as_micros();
    let before = Instant::now();
    let prepared = bitmap(&sample.image)?;
    let prep = before.elapsed().as_micros();
    let (elapsed, result) = infer(&engine, &prepared)?;
    let total = start.elapsed().as_micros();
    let lang = language::selected(&engine)?;
    println!(
        "first\t{round}\t{lang}\t{:016x}\t{init}\t{create}\t{prep}\t{elapsed}\t{total}\t{}\t{result:?}",
        sample.image.fingerprint(),
        score(&result, sample.expected).0
    );
    if round == 0 {
        return Ok(());
    }
    let installed = language::installed()?;
    println!(
        "languages\t{round}\t{}",
        installed
            .iter()
            .map(|(tag, _)| tag.as_str())
            .collect::<Vec<_>>()
            .join(",")
    );
    for i in 0..if round == 3 { 34 } else { 33 } {
        sleep(Duration::from_millis(35));
        let (us, text) = infer(&engine, &prepared)?;
        println!(
            "warm\t{round}\t{i}\t{us}\t{}\t{text:?}",
            score(&text, sample.expected).0
        );
    }
    let cases = fixtures::cases()?;
    for (tag, item) in installed {
        if tag != lang && !matches!(tag.as_str(), "en-US" | "zh-Hans-CN") {
            continue;
        }
        let alternate;
        let selected = if tag == lang {
            &engine
        } else {
            alternate = language::create(&item)?;
            &alternate
        };
        if language::selected(selected)? != tag {
            return Err("OCR language changed".into());
        }
        for case in &cases {
            compare(selected, &tag, case, round)?;
        }
    }
    Ok(())
}
#[test]
fn exact_matching_preserves_failures() {
    assert_eq!(score("中 文", "中文"), (0, 1));
    assert_eq!(score("O1", "01"), (0, 0));
    assert_eq!(score("", "01"), (0, 0));
}
