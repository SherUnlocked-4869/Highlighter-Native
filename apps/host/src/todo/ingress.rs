//! A URL is an optional, visible reference. Preserve the spelling the user
//! selected, but validate it again before passing it to the browser.
use super::Reference;
use url::Url;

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

#[cfg(test)]
mod tests {
    use super::*;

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
