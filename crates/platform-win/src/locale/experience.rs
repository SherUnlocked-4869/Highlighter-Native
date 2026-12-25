//! Labels shared across the 0.9.4 workflows.
pub(super) fn lookup(key: &str) -> Option<(&'static str, &'static str)> {
    Some(match key {
        "原快捷键无法恢复，请重新录入" => ("The previous shortcut could not be restored. Choose another.", "原快速鍵無法恢復，請重新錄製"),
        "新快捷键不可用，已保留原设置" => ("New shortcut unavailable. Previous setting kept.", "新快速鍵無法使用，已保留原設定"),
        "可在「快捷键」中绑定 Alt+F 或其他组合" => ("Assign Alt+F or another combination in Shortcuts.", "可在「快速鍵」中綁定 Alt+F 或其他組合"),
        "文档识别与快速转文档" => ("Document recognition and quick conversion", "文件辨識與快速轉換"),
        "使用支持图片输入的对话模型。未配置时不发送图片。" => ("Choose a chat model with image input. No images are sent when unassigned.", "使用支援圖片輸入的對話模型。未設定時不傳送圖片。"),
        "仅旧版缺少文档配置时作为图片理解候选。手动清空后不再代用。" => ("Legacy fallback for documents only. Clearing the document model disables this fallback.", "僅舊版缺少文件設定時作為圖片理解候選。手動清空後不再代用。"),
        "以下功能的模型将变更。未配置的功能需手动指定，仍要保存吗？" => ("Review changes to these features. Unassigned models must be chosen manually. Save?", "以下功能的模型將變更。未設定的功能需手動指定，仍要儲存嗎？"),
        "配置已变化，请重新核对后保存" => ("Settings changed. Review them again before saving.", "設定已變更，請重新核對後儲存"),
        "暂不可用" => ("Unavailable", "暫時無法使用"),
        "快速转文档 · 预览后确认发送图片" => ("Quick conversion · Check the image before sending", "快速轉文件 · 預覽後確認傳送圖片"),
        "待发送图片" => ("Image to send", "待傳送圖片"),
        "确认发送这张图片？" => ("Send this image?", "確認傳送這張圖片？"),
        "选区已变化，请重新确认" => ("Selection changed. Review it again.", "選區已變更，請重新確認"),
        "请先关闭其他预览或等待转换完成" => ("Close the other preview or wait for conversion.", "請先關閉其他預覽或等待轉換完成"),
        "无法打开图片预览，未发送图片" => ("Could not preview the image. Nothing was sent.", "無法開啟圖片預覽，未傳送圖片"),
        "先预览剪贴板文字，确认后发送给模型，不写回剪贴板" => ("Review clipboard text before sending it to a model. The clipboard is left unchanged.", "先預覽剪貼簿文字，確認後傳送給模型，不寫回剪貼簿"),
        "核对剪贴板原文，尚未发送" => ("Review clipboard text · Not yet sent", "核對剪貼簿原文，尚未傳送"),
        "将上方文字发给以下模型，服务可能计费" => ("Send the text above to this model. Charges may apply.", "將上方文字傳送給以下模型，服務可能計費"),
        "剪贴板内容已变化，请重新打开解释" => ("The clipboard changed. Open Explain again.", "剪貼簿內容已變更，請重新開啟解釋"),
        "确认发送" => ("Confirm and send", "確認傳送"),
        _ => return None,
    })
}
