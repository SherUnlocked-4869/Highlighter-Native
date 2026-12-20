//! Captions for the translated text pane. OCR and model text bypass lookup.
pub(super) fn lookup(key: &str) -> Option<(&'static str, &'static str)> {
    Some(match key {
        "调整分栏比例" => ("Resize panes", "調整分欄比例"),
        "原图显示失败" => ("Could not display the original image", "原圖顯示失敗"),
        "缩小" => ("Zoom out", "縮小"),
        "放大" => ("Zoom in", "放大"),
        "展开原文" => ("Show source", "展開原文"),
        "收起原文" => ("Hide source", "收起原文"),
        "重译" => ("Retry", "重譯"),
        "补译" => ("Retry", "補譯"),
        "双语" => ("Both", "雙語"),
        "复制全文" => ("Copy all", "複製全文"),
        "复制本段译文" => ("Copy result", "複製本段譯文"),
        "复制本段原文" => ("Copy source", "複製本段原文"),
        "请先保存或取消本段修改" => (
            "Save or cancel this edit before closing.",
            "請先儲存或取消本段修改",
        ),
        "补译缺失段落" => ("Retry missing", "補譯缺失段落"),
        "定位下一处缺译" => ("Show next missing translation", "定位下一處缺譯"),
        "减小译文字号" => ("Decrease translation font size", "減小譯文字號"),
        "增大译文字号" => ("Increase translation font size", "增大譯文字號"),
        _ => return None,
    })
}
