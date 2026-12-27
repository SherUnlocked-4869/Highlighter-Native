//! Explicit, path-free references to existing media. Local files and web
//! addresses are the exception; validate again before opening their location.
use super::{Reference, runtime::Transfer};
use crate::{gallery, recording::FrameSource};
use url::Url;

mod file;
pub use file::local_file;
mod links;
#[cfg(test)]
pub(crate) use links::capture_links_in;
pub use links::{CaptureLink, capture_links};

pub fn web_address(text: &str) -> Option<Reference> {
    let target = text.trim();
    let (scheme, tail) = target.split_once("://")?;
    if !["http", "https"].iter().any(|s| scheme.eq_ignore_ascii_case(s))
        || target.encode_utf16().count() > 32_768
        || target.chars().any(|c| {
            c.is_whitespace()
                || c.is_control()
                || matches!(c, '"' | '\\' | '<' | '>' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        || tail.split(['/', '?', '#']).next().is_none_or(|host| host.is_empty() || host.contains('@'))
    {
        return None;
    }
    let url = Url::parse(target).ok()?;
    if !url.has_host() || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    Some(Reference {
        kind: "网址".into(),
        target: target.to_owned(),
        offset_ms: None,
    })
}

pub fn capture(item: &gallery::Item) -> Result<Transfer, &'static str> {
    item.original()
        .ok_or("原截图已变更或无法访问，请刷新截图历史")?;
    Ok(Transfer {
        source: "截图历史".into(),
        text: format!("跟进截图 · {}", item.date),
        reference: Some(Reference {
            kind: "截图历史".into(),
            target: item.reference_key()?,
            offset_ms: None,
        }),
        ..Default::default()
    })
}

pub fn marker(id: &str, source: FrameSource, at: u64) -> Result<Transfer, &'static str> {
    Ok(Transfer {
        source: "录屏标记".into(),
        text: format!(
            "跟进录屏标记 · {:02}:{:02}:{:02}.{:03}",
            at / 3_600_000,
            at / 60_000 % 60,
            at / 1_000 % 60,
            at % 1_000
        ),
        reference: Some(Reference {
            kind: "录屏标记".into(),
            target: source.reference_key(id)?,
            offset_ms: Some(at),
        }),
        ..Default::default()
    })
}

pub enum Media {
    Screenshot {
        width: u32,
        height: u32,
        pixels: Vec<u8>,
        caption: String,
    },
    Marker {
        png: Vec<u8>,
        at: u64,
    },
}

/// Read on a worker only after the user asks to locate the reference. Never
/// trust a task-provided file path for image or media decoding.
pub fn preview(reference: &Reference, cancelled: impl Fn() -> bool) -> Result<Media, &'static str> {
    const INVALID: &str = "来源引用无效";
    const GONE: &str = "原截图已清理、变更或无法访问";
    let key = &reference.target;
    let (id, stamp) = key.split_once('|').ok_or(INVALID)?;
    if id.is_empty()
        || id.len() > 192
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        || stamp.len() != 64
        || !stamp.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(INVALID);
    }
    match (reference.kind.as_str(), reference.offset_ms) {
        ("截图历史", None) => {
            let document = id.split_once("-v").map_or(id, |(base, _)| base);
            let item = gallery::list_with_refresh(true)?
                .into_iter()
                .find(|item| item.document_id() == document)
                .and_then(|item| item.reference_preview(key))
                .ok_or(GONE)?;
            let (width, height, pixels) = item.preview_overview(2048, cancelled).ok_or(GONE)?;
            Ok(Media::Screenshot {
                width,
                height,
                pixels,
                caption: format!(
                    "{} · 版本 {} · {}×{}",
                    item.date, item.version, item.width, item.height
                ),
            })
        }
        ("录屏标记", Some(at)) if !cancelled() => {
            let png = FrameSource::marker_preview(key, at)?;
            Ok(Media::Marker { png, at })
        }
        _ => Err(INVALID),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_paths_and_invalid_references_before_looking_up_history() {
        for (kind, target, offset_ms) in [
            ("截图历史", r"C:\never\opened.png", None),
            ("录屏标记", r"\\never\opened|bad", Some(50)),
            ("网址", "https://example.test", None),
        ] {
            let r = Reference {
                kind: kind.into(),
                target: target.into(),
                offset_ms,
            };
            assert!(matches!(preview(&r, || false), Err("来源引用无效")));
        }
    }

    #[test]
    fn keeps_the_selected_web_address_including_query_and_fragment() {
        let raw = "HTTPS://Example.test:8443/工单?id=17&path=a%2Fb#note";
        let link = web_address(&format!("\r\n {raw}  ")).unwrap();
        assert_eq!(link.kind, "网址");
        assert_eq!(link.target, raw);
        assert_eq!(link.offset_ms, None);
        assert!(web_address("http://[::1]:8080/").is_some());
    }

    #[test]
    fn refuses_commands_local_files_and_ambiguous_text() {
        for text in [
            "看一下 https://example.test",
            "https://example.test\n另一条",
            "https:///missing",
            "https://?query",
            "https:example.test",
            "//example.test",
            "file:///C:/report.txt",
            r"C:\report.txt",
            "javascript:alert(1)",
            "https://bad.test@good.test",
            "http://user:pass@example.test",
            "http://example.test:99999",
            "http://@example.test",
            "https://a.test\\b",
            "https://a.test/\"a\"",
            "https://a.test/\u{202e}abc",
            "https://a.test/\0x",
        ] {
            assert!(web_address(text).is_none(), "{text:?}");
        }
        assert!(web_address(&format!("https://x.test/{}", "🙂".repeat(16384))).is_none());
    }
}
