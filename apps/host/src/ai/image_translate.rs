//! Direct image translation is an independent feature. Never borrow a chat,
//! document or OCR assignment when deciding where to send a screenshot.
use super::*;

pub const FEATURE: &str = "image-translate";
pub const DEFAULT_MODEL: &str = "Index-Translate-35B-A3B";
const SMALL_MODEL: &str = "Index-Translate-9B";
const BASE: &str = "https://index-translate.bilibili.com/v1";
pub const NO_MODEL: &str = "请在「模型与翻译 → 功能模型」为图片翻译选择支持图片输入的模型";
pub const DEFAULT_PROMPT: &str = "按自然阅读顺序完整翻译，结合画面和上下文理解原文。保留标题、段落、列表和表格结构，表格可用 Markdown。统一术语，保留数字、单位、网址、代码、路径和快捷键。无法辨认的内容标记为「[无法辨认]」，不要猜测或补写。";

pub(super) fn official_provider() -> Provider {
    Provider {
        id: "bilibili".into(),
        name: "bilibili".into(),
        base_url: BASE.into(),
        protocol: "openai-chat".into(),
        enabled: true,
        models: [DEFAULT_MODEL, SMALL_MODEL]
            .into_iter()
            .map(|id| Model {
                id: id.into(),
                name: id.into(),
                capabilities: ModelCapabilities {
                    vision: true,
                    tasks: vec!["translation".into()],
                    ..Default::default()
                },
            })
            .collect(),
        ..Default::default()
    }
}

// A provider's display name is not proof of the server's identity.
pub fn official(base: &str) -> bool {
    endpoint(base).is_ok_and(|url| url.as_str().trim_end_matches('/') == BASE)
}

pub fn index_model(id: &str) -> bool {
    [DEFAULT_MODEL, SMALL_MODEL, "Index-Translate-2B"]
        .iter()
        .any(|known| id.eq_ignore_ascii_case(known))
}

pub fn available(provider: &Provider, model: &Model) -> bool {
    // Existing catalogs predate the vision flag for these official IDs.
    model.capabilities.vision || (index_model(&model.id) && official(&provider.base_url))
}

pub fn unassigned() -> Assignment {
    Assignment {
        feature: FEATURE.into(),
        ..Default::default()
    }
}

pub fn valid_choice(providers: &[Provider], row: &Assignment) -> bool {
    row.feature == FEATURE
        && ((row.provider_id.is_empty() && row.model.is_empty())
            || providers.iter().any(|p| {
                p.id == row.provider_id
                    && p.models
                        .iter()
                        .any(|m| m.id == row.model && available(p, m))
            }))
}

// Absence means old settings. An explicit empty assignment, e.g. after a
// deletion, must survive saves and must NOT resolve back to the public API.
pub fn assignment(providers: &[Provider], assignments: &[Assignment]) -> Assignment {
    if let Some(row) = assignments.iter().find(|a| a.feature == FEATURE) {
        return if valid_choice(providers, row) {
            row.clone()
        } else {
            unassigned()
        };
    }
    let candidates = providers.iter().filter(|p| {
        official(&p.base_url)
            && matches!(p.connection.request_path.as_str(), "" | "/chat/completions")
            && p.models
                .iter()
                .any(|m| m.id.eq_ignore_ascii_case(DEFAULT_MODEL))
    });
    let mut named = candidates
        .clone()
        .filter(|p| p.name.trim().eq_ignore_ascii_case("bilibili"));
    let mut all = candidates;
    let selected = match named.next() {
        Some(p) if named.next().is_none() => Some(p),
        None => all.next().filter(|_| all.next().is_none()),
        _ => None,
    };
    let Some(provider) = selected else {
        return unassigned();
    };
    let model = provider
        .models
        .iter()
        .find(|m| m.id.eq_ignore_ascii_case(DEFAULT_MODEL))
        .unwrap();
    Assignment {
        feature: FEATURE.into(),
        provider_id: provider.id.clone(),
        model: model.id.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_profiles_prefer_official_35b_even_if_9b_is_first() {
        let mut p = official_provider();
        p.id = "custom-17".into();
        p.models.reverse();
        p.models
            .iter_mut()
            .for_each(|m| m.capabilities = Default::default());
        p.base_url.push('/');
        let providers = [Provider::default(), p];
        let row = assignment(&providers, &[]);
        assert_eq!(row.provider_id, "custom-17");
        assert_eq!(row.model, DEFAULT_MODEL);
        let small = Assignment {
            model: SMALL_MODEL.into(),
            ..row
        };
        assert_eq!(
            assignment(&providers, std::slice::from_ref(&small)).model,
            SMALL_MODEL
        );
        assert!(valid_choice(&providers, &small));
        assert!(assignment(&providers, &[unassigned()]).model.is_empty());
    }

    #[test]
    fn never_redirect_a_missing_choice_or_trust_a_display_name() {
        let mut p = official_provider();
        let saved = assignment(std::slice::from_ref(&p), &[]);
        for url in [
            "https://index-translate.bilibili.com.example.com/v1",
            "https://index-translate.bilibili.com:8443/v1",
            "https://example.com/v1",
        ] {
            p.base_url = url.into();
            assert!(!official(url));
            assert!(assignment(std::slice::from_ref(&p), &[]).model.is_empty());
        }
        p.id = "private".into();
        p.models[0].id = "my-model".into();
        let providers = [p, official_provider()];
        let custom = Assignment {
            feature: FEATURE.into(),
            provider_id: "private".into(),
            model: "my-model".into(),
        };
        assert!(valid_choice(&providers, &custom));
        assert_eq!(
            assignment(&providers, std::slice::from_ref(&custom)).model,
            "my-model"
        );
        assert!(assignment(&providers[1..], &[custom]).model.is_empty());
        assert!(assignment(&providers[..1], &[saved]).model.is_empty());
        assert!(!available(&providers[0], &Model::default()));
    }
}
