//! History export and reference checks. User-entered captions are never keys.
pub(super) fn lookup(key: &str) -> Option<(&'static str, &'static str)> {
    Some(match key {
        "截图或文字索引已变更，请重新核对" => (
            "The screenshot or its text index changed. Review it again.",
            "截圖或文字索引已變更，請重新核對",
        ),
        "文字索引无法读取，原文件已保留" => (
            "Could not read the text index. The original file was preserved.",
            "無法讀取文字索引，已保留原始檔案",
        ),
        "截图尺寸无效" => ("Invalid screenshot dimensions.", "截圖尺寸無效"),
        "保存目标已变化或无法核对，请重新选择文件名" => (
            "The save target changed or could not be verified. Choose a filename again.",
            "儲存目標已變更或無法核對，請重新選擇檔名",
        ),
        "按宽分页最多支持 50 页" => (
            "Fit-width export supports up to 50 pages.",
            "按寬分頁最多支援 50 頁",
        ),
        "截图版本已变化，请重新核对" => (
            "The screenshot version changed. Check it again.",
            "截圖版本已變更，請重新核對",
        ),
        "图片说明" => ("Image caption", "圖片說明"),
        "可选说明，最多 40 字" => (
            "Optional caption, up to 40 characters",
            "選填說明，最多 40 字",
        ),
        "选中的截图已变化，请刷新后重选" => (
            "The selected screenshots changed. Refresh and select again.",
            "選取的截圖已變更，請重新整理後再選",
        ),
        "截图已变化、缺失或不可用，请移除此格或返回列表重新选择" => (
            "The image changed or is unavailable. Remove the cell or go back and select again.",
            "截圖已變更、遺失或無法使用，請移除此格或返回清單重新選擇",
        ),
        "请选择 2–9 张不同的截图" => (
            "Choose 2–9 different screenshots.",
            "請選擇 2–9 張不同的截圖",
        ),
        "同一张截图只能加入一次" => (
            "Each screenshot can appear only once.",
            "同一張截圖只能加入一次",
        ),
        "已取消拼图" => ("Image composition cancelled.", "已取消拼圖"),
        "无法分配拼图空间" => (
            "Insufficient memory for the combined image.",
            "無法配置拼圖空間",
        ),
        "截图已变化、损坏或格式不支持，请核对这一格" => (
            "This image changed, is damaged or has an unsupported format. Check the cell.",
            "截圖已變更、損毀或格式不支援，請核對這一格",
        ),
        "不能覆盖截图历史，请改用其他文件名" => (
            "Choose a different name to avoid overwriting a history image.",
            "無法覆寫截圖歷史，請改用其他檔名",
        ),
        "拼图预览已失效，请重新生成" => (
            "The preview is out of date. Generate it again.",
            "拼圖預覽已失效，請重新產生",
        ),
        "无法绘制编号或说明，请重试" => (
            "The number or caption could not be drawn. Try again.",
            "無法繪製編號或說明，請重試",
        ),
        "说明须为单行且不超过 40 字，当前宽度不足时请缩短" => (
            "Use one line of up to 40 characters. Shorten the caption if it is too wide.",
            "說明須為單行且不超過 40 字，目前寬度不足時請縮短",
        ),
        "无法生成拼图预览" => (
            "Could not generate the combined image preview.",
            "無法產生拼圖預覽",
        ),
        "无法读取拼图预览" => (
            "Could not read the combined image preview.",
            "無法讀取拼圖預覽",
        ),
        _ => return None,
    })
}

#[test]
fn history_errors_and_field_captions_use_the_shared_lookup() {
    for key in [
        "截图或文字索引已变更，请重新核对",
        "文字索引无法读取，原文件已保留",
        "截图尺寸无效",
        "保存目标已变化或无法核对，请重新选择文件名",
        "按宽分页最多支持 50 页",
        "截图版本已变化，请重新核对",
        "图片说明",
        "可选说明，最多 40 字",
        "截图已变化、损坏或格式不支持，请核对这一格",
        "说明须为单行且不超过 40 字，当前宽度不足时请缩短",
    ] {
        let (en, tw) = crate::locale::search_names(key).unwrap();
        assert!(!en.is_empty() && !tw.is_empty());
        assert_eq!(Some((en, tw)), lookup(key));
    }
}
