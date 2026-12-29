//! Persistent local-search preferences. Only settings live here; queries,
//! results, previews and selected paths are never written to the registry.
use crate::preferences;
use serde::{Deserialize, Serialize};

mod placement;
pub use placement::PanelPlacement;

pub const KEY: &str = "LocalSearchV1";
pub const MAX_BYTES: usize = 96 * 1024;
pub const PAGE_SIZE: usize = 30;
pub const MAX_RESULTS_MIN: u32 = 100;
pub const MAX_RESULTS_MAX: u32 = 2000;
pub const MAX_CATEGORIES: usize = 64;
pub const DEFAULT_MAX_RESULTS: u32 = 600;
pub const SORT_MODES: [&str; 8] = [
    "modified-desc",
    "modified-asc",
    "name-asc",
    "name-desc",
    "path-asc",
    "path-desc",
    "size-asc",
    "size-desc",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    pub id: String,
    pub label: String,
    pub rule: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchSettings {
    pub match_path: bool,
    pub max_results: u32,
    pub sort_mode: String,
    pub use_bundled_everything: bool,
    pub categories: Vec<Category>,
}
pub fn default_categories() -> Vec<Category> {
    [
        ("all", "全部", ""),
        ("folder", "文件夹", "folder:"),
        ("excel", "EXCEL", "ext:xls;xlsx;xlsm;csv"),
        ("word", "WORD", "ext:doc;docx;rtf"),
        ("ppt", "PPT", "ext:ppt;pptx"),
        ("pdf", "PDF", "ext:pdf"),
        ("image", "图片", "ext:jpg;jpeg;png;gif;webp;bmp;svg;ico"),
        ("video", "视频", "ext:mp4;mkv;avi;mov;wmv;flv;webm"),
        ("audio", "音频", "ext:mp3;wav;flac;aac;ogg;m4a"),
        ("archive", "压缩文件", "ext:zip;rar;7z;tar;gz;iso"),
    ]
    .into_iter()
    .map(|(id, label, rule)| Category { id: id.into(), label: label.into(), rule: rule.into() })
    .collect()
}
pub fn default_settings() -> SearchSettings {
    SearchSettings {
        match_path: true,
        max_results: DEFAULT_MAX_RESULTS,
        sort_mode: "modified-desc".into(),
        use_bundled_everything: true,
        categories: default_categories(),
    }
}
pub fn valid_sort(mode: &str) -> bool {
    SORT_MODES.contains(&mode)
}
pub fn valid_category_label(label: &str) -> bool {
    !label.trim().is_empty() && label.len() <= 256 && !label.chars().any(char::is_control)
}
pub fn valid_category_rule(rule: &str) -> bool {
    rule.len() <= 2048 && !rule.chars().any(char::is_control)
}
pub fn valid_category(category: &Category) -> bool {
    !category.id.is_empty()
        && category.id.len() <= 64
        && !category.id.chars().any(char::is_control)
        && valid_category_label(&category.label)
        && valid_category_rule(&category.rule)
}
fn normalize(mut value: SearchSettings) -> Option<SearchSettings> {
    if !(MAX_RESULTS_MIN..=MAX_RESULTS_MAX).contains(&value.max_results)
        || !valid_sort(&value.sort_mode)
        || value.categories.is_empty()
        || value.categories.len() > MAX_CATEGORIES
        || !value.categories.iter().all(valid_category)
        || {
            let mut ids: Vec<&str> = value.categories.iter().map(|c| c.id.as_str()).collect();
            ids.sort_unstable();
            ids.dedup();
            ids.len() != value.categories.len()
        }
    {
        return None;
    }
    for category in &mut value.categories {
        category.label = category.label.trim().to_owned();
        category.rule = category.rule.trim().to_owned();
    }
    Some(value)
}
impl SearchSettings {
    pub fn load() -> Self {
        let Ok(Some(bytes)) = preferences::binary(KEY, MAX_BYTES) else {
            return default_settings();
        };
        serde_json::from_slice::<SearchSettings>(&bytes)
            .ok()
            .and_then(normalize)
            .unwrap_or_else(default_settings)
    }
    pub fn save(&self) -> bool {
        let Some(value) = normalize(self.clone()) else { return false };
        let Ok(bytes) = serde_json::to_vec(&value) else { return false };
        bytes.len() <= MAX_BYTES && preferences::set_binary(KEY, &bytes)
    }
    pub fn save_match_path(&self, enabled: bool) -> bool {
        let mut next = self.clone();
        next.match_path = enabled;
        next.save()
    }
    pub fn save_max_results(&self, max_results: u32) -> Option<u32> {
        let mut next = self.clone();
        next.max_results = max_results.clamp(MAX_RESULTS_MIN, MAX_RESULTS_MAX);
        next.save().then_some(next.max_results)
    }
    pub fn save_sort_mode(&self, mode: &str) -> bool {
        if !valid_sort(mode) {
            return false;
        }
        let mut next = self.clone();
        next.sort_mode = mode.to_owned();
        next.save()
    }
    pub fn save_use_bundled(&self, enabled: bool) -> bool {
        let mut next = self.clone();
        next.use_bundled_everything = enabled;
        next.save()
    }
    pub fn save_categories(&self, categories: Vec<Category>) -> Option<Vec<Category>> {
        let mut next = self.clone();
        next.categories = categories;
        let value = normalize(next)?;
        value.save().then(|| value.categories)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn category_limits_use_utf8_bytes_and_allow_the_empty_all_files_rule() {
        assert!(!valid_category_label("  "));
        assert!(valid_category_label(&"文".repeat(85)));
        assert!(!valid_category_label(&"文".repeat(86)));
        assert!(!valid_category_label("a\nb"));
        assert!(valid_category_rule(""));
        assert!(valid_category_rule(&"r".repeat(2048)));
        assert!(!valid_category_rule(&"r".repeat(2049)));
        assert!(!valid_category_rule("a\tb"));
        let mut settings = default_settings();
        settings.categories = (0..MAX_CATEGORIES).map(|n| Category {
            id: n.to_string(), label: "custom".into(), rule: String::new(),
        }).collect();
        assert!(normalize(settings.clone()).is_some());
        settings.categories.push(default_categories().remove(0));
        assert!(normalize(settings).is_none());
    }

    #[test]
    fn defaults_and_validation_match_original_rules() {
        let value = default_settings();
        assert!(value.match_path);
        assert_eq!(value.max_results, 600);
        assert_eq!(value.categories.len(), 10);
        assert_eq!(value.categories[0].id, "all");
        assert_eq!(value.categories[0].rule, "");
        assert_eq!(value.categories[1].rule, "folder:");
        assert_eq!(value.categories[2].rule, "ext:xls;xlsx;xlsm;csv");
        assert!(normalize(value.clone()).is_some());
        let mut bad = value.clone();
        bad.max_results = 99;
        assert!(normalize(bad).is_none());
        let mut bad = value.clone();
        bad.sort_mode = "unknown".into();
        assert!(normalize(bad).is_none());
        let mut empty = value.clone();
        empty.categories.clear();
        assert!(normalize(empty).is_none());
        let mut duplicate = value.clone();
        duplicate.categories[1].id = "all".into();
        assert!(normalize(duplicate).is_none());
        let mut blank = value;
        blank.categories[0].label = "   ".into();
        assert!(normalize(blank).is_none());
    }
}
