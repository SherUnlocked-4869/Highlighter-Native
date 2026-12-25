//! Labels shared across the 0.9.4 workflows.
pub(super) fn lookup(key: &str) -> Option<(&'static str, &'static str)> {
    Some(match key {
        "原快捷键无法恢复，请重新录入" => ("The previous shortcut could not be restored. Choose another.", "原快速鍵無法恢復，請重新錄製"),
        "新快捷键不可用，已保留原设置" => ("New shortcut unavailable. Previous setting kept.", "新快速鍵無法使用，已保留原設定"),
        "可在「快捷键」中绑定 Alt+F 或其他组合" => ("Assign Alt+F or another combination in Shortcuts.", "可在「快速鍵」中綁定 Alt+F 或其他組合"),
        _ => return None,
    })
}
