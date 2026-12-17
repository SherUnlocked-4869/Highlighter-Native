//! Static labels for the GPUI tool windows. Raw content, file names, model
//! output and the host's state / command strings are never lookup keys.
pub(super) fn lookup(key: &str) -> Option<(&'static str, &'static str)> {
    Some(match key {
        "Highlighter 文档识别" => ("Highlighter Document recognition", "Highlighter 文件辨識"),
        "Highlighter 智能拆图" => ("Highlighter Smart split", "Highlighter 智慧拆圖"),
        "Highlighter 二维码识别" => ("Highlighter QR code reader", "Highlighter QR 碼辨識"),
        "双语对照" => ("Bilingual view", "雙語對照"),
        "搜索历史文本、文件名或路径" => ("Search history, file names or paths", "搜尋歷史文字、檔名或路徑"),
        "就上面的结果继续追问…" => ("Ask a follow-up question…", "就上面的結果繼續追問…"),
        "份数或步长" => ("Count or interval", "份數或間距"),
        "切线坐标" => ("Cut position", "切線座標"),
        "源图像素" => ("Source pixels", "原圖像素"),
        "编辑译文" => ("Edit translation", "編輯譯文"),
        _ => return None,
    })
}
