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
        "不译" => ("Skip", "不譯"),
        "已跳过" => ("Skipped", "已略過"),
        "恢复翻译" => ("Unskip", "恢復翻譯"),
        "取消选择" => ("Clear selection", "取消選取"),
        "段落已变化，请重新选择" => (
            "Paragraphs changed. Select them again.",
            "段落已變更，請重新選取",
        ),
        "正在翻译，请稍后再试" => (
            "Translation in progress. Try again shortly.",
            "正在翻譯，請稍後再試",
        ),
        "翻译网关超时（HTTP 504），请稍后补译" => (
            "Gateway timed out (HTTP 504). Retry missing paragraphs later.",
            "翻譯閘道逾時（HTTP 504），請稍後補譯",
        ),
        "翻译服务响应超时，正在分批重试" => (
            "Service timed out. Retrying in smaller batches…",
            "翻譯服務回應逾時，正在分批重試",
        ),
        "翻译服务请求失败，请检查模型和接口设置" => (
            "Translation request failed. Check the model and endpoint.",
            "翻譯服務請求失敗，請檢查模型和介面設定",
        ),
        "无法连接翻译服务，请检查网络或代理" => (
            "Could not reach the translation service. Check the network or proxy.",
            "無法連線至翻譯服務，請檢查網路或代理",
        ),
        "译文被截断，已保留原文" => (
            "Translation was cut short. Original kept.",
            "譯文被截斷，已保留原文",
        ),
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
