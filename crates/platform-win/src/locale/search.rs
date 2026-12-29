//! Local search settings, custom picker labels, the search window and
//! Everything status captions in Simplified, English and Traditional Chinese.
pub(super) fn lookup(key: &str) -> Option<(&'static str, &'static str)> {
    Some(match key {
        "本地搜索" => ("Local search", "本機搜尋"),
        "Highlighter 本地搜索" => ("Highlighter Local search", "Highlighter 本機搜尋"),
        "使用 Everything 快速搜索本地文件，按 Ctrl+Enter 打开文件所在目录。" => ("Search local files quickly with Everything; press Ctrl+Enter to open the folder that holds a file.", "使用 Everything 快速搜尋本機檔案，按 Ctrl+Enter 開啟檔案所在目錄。"),
        "使用 Everything 快速查找本机文件并打开或定位" => ("Find local files quickly with Everything and open or reveal them", "使用 Everything 快速尋找本機檔案並開啟或定位"),
        "搜索" => ("Search", "搜尋"),
        "运行状态" => ("Status", "執行狀態"),
        "正在检测 Everything" => ("Detecting Everything", "正在偵測 Everything"),
        "无法连接，请检查索引进度和运行权限" => ("Can't connect. Check indexing and permissions.", "無法連線，請檢查索引進度和執行權限"),
        "正在加载索引，请稍后重新检查" => ("Loading the index. Check again shortly.", "正在載入索引，請稍後重新檢查"),
        "打开搜索窗口时会按需启动内置组件" => ("Opening search will start bundled Everything.", "開啟搜尋視窗時會視需要啟動內建元件"),
        "请启动 Everything 或开启下方的自动启动" => ("Start Everything or enable auto-start below.", "請啟動 Everything 或開啟下方的自動啟動"),
        "请启动 Everything 后重新检查" => ("Start Everything, then check again.", "請啟動 Everything 後重新檢查"),
        "优先连接已有实例，未运行时按需启动" => ("Starts only if no instance is running.", "優先連線現有執行個體，未執行時視需要啟動"),
        "检查中" => ("Checking", "檢查中"),
        "打开搜索窗口" => ("Open the search window", "開啟搜尋視窗"),
        "也可在快捷键设置中自定义快捷键" => ("A shortcut can also be set under Hotkeys", "也可在快速鍵設定中自訂快速鍵"),
        "打开" => ("Open", "開啟"),
        "匹配路径" => ("Match path", "符合路徑"),
        "普通关键字同时匹配文件名与完整路径" => ("A plain keyword matches both the file name and the full path", "一般關鍵字同時符合檔案名稱與完整路徑"),
        "单次结果上限" => ("Result limit per query", "單次結果上限"),
        "每次查询最多返回的结果数量（100 - 2000）" => ("The most results a single query returns (100 - 2000)", "每次查詢最多回傳的結果數量（100 - 2000）"),
        "外接模式 · 仅连接已安装的 Everything" => ("External mode · Uses an installed Everything instance", "外接模式 · 僅連線已安裝的 Everything"),
        "自动启动内置 Everything" => ("Start bundled Everything automatically", "自動啟動內建 Everything"),
        "此版本未随包提供 Everything，请在系统安装并启动 Everything；内置启动暂不可用。" => ("This build does not ship Everything. Install and start Everything on the system; bundled startup is unavailable.", "此版本未隨包提供 Everything，請在系統安裝並啟動 Everything；內建啟動暫時無法使用。"),
        "搜索分类" => ("Search categories", "搜尋分類"),
        "添加分类" => ("Add category", "新增分類"),
        "恢复默认分类" => ("Restore default categories", "還原預設分類"),
        "保存分类" => ("Save categories", "儲存分類"),
        "保存" => ("Save", "儲存"),
        "规则" => ("Rule", "規則"),
        "名称" => ("Name", "名稱"),
        "规则，如 ext:pdf 或 folder:" => ("Rule, e.g. ext:pdf or folder:", "規則，如 ext:pdf 或 folder:"),
        "删除" => ("Delete", "刪除"),
        "暂无分类" => ("No categories", "尚無分類"),
        "新分类" => ("New category", "新分類"),
        "至少保留一个分类" => ("Keep at least one category", "至少保留一個分類"),
        "最多可添加 64 个分类" => ("Up to 64 categories", "最多可新增 64 個分類"),
        "请输入分类名称，要移除此行请点删除" => ("Enter a name or choose Delete to remove this row", "請輸入分類名稱，要移除此列請按刪除"),
        "名称最多 256 字节，不能含控制字符" => ("Name must be at most 256 bytes, without control characters", "名稱最多 256 位元組，不能含控制字元"),
        "规则最多 2048 字节，不能含控制字符" => ("Rule must be at most 2048 bytes, without control characters", "規則最多 2048 位元組，不能含控制字元"),
        "恢复默认分类？" => ("Restore default categories?", "還原預設分類？"),
        "自定义分类和未保存的分类更改都将被覆盖。" => ("This will replace your custom categories and discard unsaved category changes.", "自訂分類和未儲存的分類變更都將被覆寫。"),
        "分类已更改，请重新确认" => ("Categories changed. Please confirm again.", "分類已變更，請重新確認"),
        "分类已保存" => ("Categories saved", "分類已儲存"),
        "已恢复默认分类" => ("Default categories restored", "已還原預設分類"),
        "无法保存本地搜索设置" => ("Could not save local search settings", "無法儲存本機搜尋設定"),
        "请输入 100 到 2000 之间的整数" => ("Enter a whole number from 100 to 2000", "請輸入 100 到 2000 之間的整數"),
        "上限已保存" => ("Limit saved", "上限已儲存"),
        "未运行" => ("Not running", "未執行"),
        "运行中" => ("Running", "執行中"),
        "已就绪" => ("Ready", "已就緒"),
        "异常" => ("Error", "異常"),
        "启动中" => ("Starting", "啟動中"),
        "检测中" => ("Detecting", "偵測中"),
        "检查失败" => ("Check failed", "檢查失敗"),
        "Everything 运行中" => ("Everything is running", "Everything 執行中"),
        "未检测到运行中的 Everything，打开搜索窗口时将使用已安装的 Everything" => ("No running Everything detected; opening the search window will use your installed Everything", "未偵測到執行中的 Everything，開啟搜尋視窗時將使用已安裝的 Everything"),
        "检测到 Everything，但无法与之通信（可能正在加载索引或权限不一致）" => ("Everything was detected but cannot be reached (its index may still be loading, or the privilege level differs)", "偵測到 Everything，但無法與之通訊（可能正在載入索引或權限不一致）"),
        "Everything 尚未就绪，请稍候或重新检查" => ("Everything is not ready yet; wait or check again", "Everything 尚未就緒，請稍候或重新檢查"),
        "本地搜索组件不可用" => ("The local search component is unavailable", "本機搜尋元件無法使用"),
        "重新检查" => ("Check again", "重新檢查"),
        "打开 Everything 下载页" => ("Open the Everything download page", "開啟 Everything 下載頁"),
        "搜索本地文件（支持 Everything 语法，如 ext:pdf 报告）" => ("Search local files (Everything syntax works, e.g. ext:pdf report)", "搜尋本機檔案（支援 Everything 語法，如 ext:pdf 報告）"),
        "清空" => ("Clear", "清除"),
        "关闭 (Esc)" => ("Close (Esc)", "關閉 (Esc)"),
        "输入关键字开始搜索" => ("Type a keyword to start searching", "輸入關鍵字開始搜尋"),
        "正在搜索..." => ("Searching...", "正在搜尋..."),
        "没有找到结果" => ("No results found", "沒有找到結果"),
        "正在检测 Everything..." => ("Detecting Everything...", "正在偵測 Everything..."),
        "Everything 已就绪" => ("Everything is ready", "Everything 已就緒"),
        " · 索引暂无内容（可能需要以管理员身份运行 Everything 或安装 Everything 服务）" => (" · the index is empty (Everything may need to run as administrator, or the Everything service may need to be installed)", " · 索引暫無內容（可能需要以系統管理員身分執行 Everything 或安裝 Everything 服務）"),
        "打开所在目录" => ("Open containing folder", "開啟所在資料夾"),
        "复制路径" => ("Copy path", "複製路徑"),
        "同时匹配文件名和完整路径" => ("Match both the file name and the full path", "同時匹配檔案名稱與完整路徑"),
        "排序方式" => ("Sort order", "排序方式"),
        "查询失败" => ("The query failed", "查詢失敗"),
        "已复制路径" => ("Path copied", "已複製路徑"),
        "复制失败" => ("Copy failed", "複製失敗"),
        "关闭预览" => ("Close preview", "關閉預覽"),
        "正在生成预览…" => ("Building preview...", "正在產生預覽…"),
        "无法读取此文件" => ("This file cannot be read", "無法讀取此檔案"),
        "此文件类型暂不支持内容预览" => ("No content preview for this file type", "此檔案類型暫不支援內容預覽"),
        "这是一个文件夹，不提供内容预览" => ("This is a folder; folders have no content preview", "這是一個資料夾，不提供內容預覽"),
        "二进制文件，无法以文本预览" => ("Binary file; text preview is unavailable", "二進位檔案，無法以文字預覽"),
        "文件为空" => ("The file is empty", "檔案為空"),
        "图片超过大小上限，未加载预览" => ("The image exceeds the size limit and was not loaded", "圖片超過大小上限，未載入預覽"),
        "内容过大，仅显示前 512 KiB" => ("Content is large; showing the first 512 KiB", "內容過大，僅顯示前 512 KiB"),
        "不是有效的 JSON，按原文显示" => ("Not valid JSON; shown as plain text", "不是有效的 JSON，以原文顯示"),
        "文件信息" => ("File information", "檔案資訊"),
        "大小" => ("Size", "大小"),
        "修改时间" => ("Modified", "修改時間"),
        "按空格键关闭预览" => ("Press Space to close the preview", "按空白鍵關閉預覽"),
        "全部" => ("All", "全部"),
        "文件夹" => ("Folder", "資料夾"),
        "图片" => ("Images", "圖片"),
        "视频" => ("Videos", "影片"),
        "音频" => ("Audio", "音訊"),
        "压缩文件" => ("Archives", "壓縮檔"),
        "按修改时间降序" => ("Newest modified first", "依修改時間遞減"),
        "按修改时间升序" => ("Oldest modified first", "依修改時間遞增"),
        "按名称升序" => ("Name A to Z", "依名稱遞增"),
        "按名称降序" => ("Name Z to A", "依名稱遞減"),
        "按路径升序" => ("Path A to Z", "依路徑遞增"),
        "按路径降序" => ("Path Z to A", "依路徑遞減"),
        "按大小升序" => ("Smallest first", "依大小遞增"),
        "按大小降序" => ("Largest first", "依大小遞減"),
        "查询内容过长" => ("The query is too long", "查詢內容過長"),
        "未检测到运行中的 Everything，请先安装并启动 Everything" => ("No running Everything detected. Install and start Everything first.", "未偵測到執行中的 Everything，請先安裝並啟動 Everything"),
        "Everything 已停止运行" => ("Everything is no longer running", "Everything 已停止執行"),
        "无效的文件路径" => ("Invalid file path", "無效的檔案路徑"),
        "路径已不存在" => ("The path no longer exists", "路徑已不存在"),
        "无法打开该路径" => ("Could not open the path", "無法開啟該路徑"),
        "无法定位该路径" => ("Could not locate the path", "無法定位該路徑"),
        "无法打开所在目录" => ("Could not open the containing folder", "無法開啟所在目錄"),
        "无法启动本地搜索" => ("Could not start local search", "無法啟動本機搜尋"),
        "无结果" => ("No results", "沒有結果"),
        "无法解码此图片，仅显示元数据" => (
            "This image could not be decoded; showing metadata only",
            "無法解碼此圖片，僅顯示中繼資料",
        ),
        "代码过长，仅显示前 4000 行" => (
            "Code is long; showing the first 4000 lines",
            "程式碼過長，僅顯示前 4000 行",
        ),
        "仅预览前 512 KiB，未核验完整文件" => (
            "Only the first 512 KiB are shown. The full file was not checked.",
            "僅預覽前 512 KiB，未核驗完整檔案",
        ),
        "已读完整文件，无法按 JSON 排版" => (
            "Read the entire file. Could not format as JSON.",
            "已讀完整檔案，無法按 JSON 排版",
        ),
        "排版结果过长，按原文显示" => (
            "Formatted text is too long. Showing source.",
            "排版結果過長，按原文顯示",
        ),
        "嵌套过深，按原文显示" => (
            "Too many nested levels. Showing source.",
            "巢狀層級過深，按原文顯示",
        ),
        "已统一换行" => ("Line endings normalized", "已統一換行"),
        "含无法解码的字符" => ("Some characters could not be decoded", "含無法解碼的字元"),
        "在预览中查找" => ("Find in preview", "在預覽中尋找"),
        "查找当前预览" => ("Find in this preview", "尋找目前預覽"),
        "当前预览内未找到" => ("No match in preview", "目前預覽內找不到"),
        "上一处" => ("Previous", "上一處"),
        "下一处" => ("Next", "下一處"),
        "关闭查找" => ("Close find", "關閉尋找"),
        "JSON · 排版" => ("JSON · Formatted", "JSON · 排版"),
        "JSON · 原文" => ("JSON · Source", "JSON · 原文"),
        "显示原文" => ("Show source", "顯示原文"),
        "排版" => ("Format", "排版"),
        "查找 Ctrl+F" => ("Find Ctrl+F", "尋找 Ctrl+F"),
        "Enter 下一处 · Shift+Enter 上一处 · Esc 关闭查找" => (
            "Enter next · Shift+Enter previous · Esc close find",
            "Enter 下一處 · Shift+Enter 上一處 · Esc 關閉尋找",
        ),
        "代码块过大，仅显示前 400 行" => (
            "Code block is large; showing the first 400 lines",
            "程式碼區塊過大，僅顯示前 400 行",
        ),
        "内容较大，仅显示前 2000 个块" => (
            "Content is large; showing the first 2000 blocks",
            "內容較大，僅顯示前 2000 個區塊",
        ),
        "暂存" => ("Stage", "暫存"),
        "移除暂存" => ("Unstage", "移除暫存"),
        "已暂存，隐藏 60 秒后清空" => (
            "Staged. Clears after 60 seconds hidden.",
            "已暫存，隱藏 60 秒後清空",
        ),
        "隐藏 60 秒后清空" => ("Clears after 60 seconds hidden", "隱藏 60 秒後清空"),
        "已从暂存列表移除，原文件不变" => (
            "Removed from the list. Files are unchanged.",
            "已從暫存清單移除，原檔案不變",
        ),
        "此文件已经暂存" => ("This file is already staged", "此檔案已暫存"),
        "正在核对文件，请稍候" => ("Checking files…", "正在核對檔案，請稍候"),
        "取消核对" => ("Cancel check", "取消核對"),
        "已取消核对，暂存保留" => (
            "Check cancelled. Files remain staged.",
            "已取消核對，暫存保留",
        ),
        "失效" => ("Unavailable", "失效"),
        "移除失效项" => ("Remove unavailable", "移除失效項目"),
        "部分文件已变化或不可用，本次未交付" => (
            "Some files have changed or are unavailable. Nothing was sent.",
            "部分檔案已變更或無法使用，本次未交付",
        ),
        "最多暂存 128 个文件，路径列表不超过 256 KiB" => (
            "Stage up to 128 files with a path list of up to 256 KiB",
            "最多暫存 128 個檔案，路徑清單不超過 256 KiB",
        ),
        "仅支持可核对的本地普通文件" => (
            "Only verifiable local files are supported",
            "僅支援可核對的本機普通檔案",
        ),
        "文件已变化，请刷新后重新暂存" => (
            "File changed. Refresh and stage it again.",
            "檔案已變更，請重新整理後再次暫存",
        ),
        "文件已变化、被占用或不可访问" => (
            "File changed, locked, or unavailable",
            "檔案已變更、被佔用或無法存取",
        ),
        "复制已选" => ("Copy selected", "複製已選"),
        "按住拖出" => ("Drag files", "按住拖出"),
        "已取消拖放，暂存保留" => (
            "Drag cancelled. Files remain staged.",
            "已取消拖放，暫存保留",
        ),
        "目标未接受，暂存保留" => (
            "Drop declined. Files remain staged.",
            "目標未接受，暫存保留",
        ),
        "核对期间已松开鼠标，请按住重新拖出" => (
            "Mouse released during the check. Hold and drag again.",
            "核對期間已鬆開滑鼠，請按住重新拖出",
        ),
        "检查名称" => ("Check names", "檢查名稱"),
        "原名" => ("Original", "原名"),
        "恢复原名" => ("Restore name", "還原原名"),
        "试填名称" => ("Trial name", "試填名稱"),
        "输入试填名称" => ("Try a file name", "輸入試填名稱"),
        "假想目标目录" => ("Target folder", "假想目標目錄"),
        "可选，例如 D:\\附件" => ("Optional, e.g. D:\\Files", "選填，例如 D:\\附件"),
        "试填仅供核对，复制仍用原名" => (
            "Trial names are for comparison only. Copies use the originals.",
            "試填僅供核對，複製仍用原名",
        ),
        "未检查目标已有文件" => (
            "Existing files in the target were not checked.",
            "未檢查目標已有檔案",
        ),
        "试填页不写入剪贴板" => {
            ("Clipboard writes are disabled here.", "試填頁不寫入剪貼簿")
        }
        "试填超过 32767 个 UTF-16 单元，缩短或恢复原名后继续" => (
            "Over 32,767 UTF-16 units. Shorten the name or restore the original.",
            "試填超過 32767 個 UTF-16 單元，縮短或還原原名後繼續",
        ),
        "仅按盘符绝对目录估算长度，当前未估算" => (
            "Length needs an absolute folder with a drive letter.",
            "僅按磁碟機代號絕對目錄估算長度，目前未估算",
        ),
        "↑↓ 切换文件，点击重名提示定位" => (
            "Use ↑↓ to switch files. Click a match to locate it.",
            "↑↓ 切換檔案，按一下重名提示定位",
        ),
        "原名与所在目录" => ("Original name and folder", "原名與所在目錄"),
        "试填名称与检查结果" => ("Trial name and findings", "試填名稱與檢查結果"),
        "完全重名" => ("Identical", "完全重名"),
        "可能重名" => ("Case match", "可能重名"),
        "名称不能为空" => ("A name is required", "名稱不能為空"),
        "名称不能包含路径分隔符" => (
            "Path separators are not allowed",
            "名稱不能包含路徑分隔符號",
        ),
        "含控制字符或禁用字符" => {
            ("Control or forbidden character", "含控制字元或禁用字元")
        }
        "末尾有空格或句点" => ("Trailing space or period", "結尾有空格或句點"),
        "保留设备名" => ("Reserved device name", "保留裝置名稱"),
        "待办导入不支持此设备名" => (
            "Unsupported device name for task import",
            "待辦匯入不支援此裝置名稱",
        ),
        "待办导入不支持此控制字符" => (
            "Unsupported control character for task import",
            "待辦匯入不支援此控制字元",
        ),
        "名称含替换字符，无法可靠核对" => (
            "Name contains a replacement character and cannot be checked reliably",
            "名稱含替換字元，無法可靠核對",
        ),
        "部分名称无法比较" => ("Some names could not be compared", "部分名稱無法比較"),
        "超过传统 260 限制，部分程序可能不支持" => (
            "Beyond the legacy 260 limit. Some apps may fail.",
            "超過傳統 260 限制，部分程式可能不支援",
        ),
        "复制文件" => ("Copy file", "複製檔案"),
        "已复制文件" => ("File copied", "已複製檔案"),
        "只能拖动存在的文件" => {
            ("Only existing files can be dragged", "只能拖曳存在的檔案")
        }
        "无法启动拖放" => ("Could not start dragging", "無法啟動拖放"),
        "只能复制存在的文件" => {
            ("Only existing files can be copied", "只能複製存在的檔案")
        }
        "无法准备复制内容" => ("Could not prepare the copied content", "無法準備複製內容"),
        "剪贴板忙，请稍后再试" => (
            "The clipboard is busy; try again shortly",
            "剪貼簿忙碌，請稍後再試",
        ),
        "无法清空剪贴板" => ("Could not clear the clipboard", "無法清空剪貼簿"),
        "无法复制文件" => ("Could not copy the file", "無法複製檔案"),
        "已写入，但关闭剪贴板失败，请核对后再粘贴" => (
            "Written, but the clipboard did not close. Check before pasting.",
            "已寫入，但關閉剪貼簿失敗，請核對後再貼上",
        ),
        "剪贴板已清空，内容写入失败" => (
            "Clipboard cleared, but writing failed",
            "剪貼簿已清空，內容寫入失敗",
        ),
        "剪贴板所有者已变，未复制" => (
            "The clipboard owner changed. Nothing copied.",
            "剪貼簿擁有者已變，未複製",
        ),
        "未检测到运行中的 Everything，打开搜索窗口时将使用系统实例或按需启动内置组件" => {
            (
                "No running Everything detected; opening the search window will use a system instance or start the bundled component on demand",
                "未偵測到執行中的 Everything，開啟搜尋視窗時將使用系統執行個體或依需求啟動內建元件",
            )
        }
        "未检测到运行中的 Everything，当前仅连接系统已安装的 Everything（外接模式）" => {
            (
                "No running Everything detected; currently using only your installed Everything (external mode)",
                "未偵測到執行中的 Everything，目前僅連線系統已安裝的 Everything（外接模式）",
            )
        }
        "未检测到运行中的 Everything，打开搜索窗口时可使用系统实例或按需启动内置组件" => {
            (
                "No running Everything detected; opening the search window can use a system instance or start the bundled component on demand",
                "未偵測到執行中的 Everything，開啟搜尋視窗時可使用系統執行個體或依需求啟動內建元件",
            )
        }
        "未检测到运行中的 Everything，当前为外接模式，请先安装并启动 Everything" => {
            (
                "No running Everything detected; currently in external mode, install and start Everything first",
                "未偵測到執行中的 Everything，目前為外接模式，請先安裝並啟動 Everything",
            )
        }
        "已检测到随包 Everything 组件；优先连接现有实例，未运行且开启此开关时按需启动。" => {
            (
                "A bundled Everything component was found; existing instances are preferred and the bundled one starts on demand only when none is running and this switch is on.",
                "已偵測到隨附 Everything 元件；優先連線現有執行個體，未執行且開啟此開關時依需求啟動。",
            )
        }
        "当前版本未随包提供 Everything 或缺少许可文件，仅连接系统已有实例（外接模式）；内置启动不可用。" => {
            (
                "This build does not include Everything or is missing its license file; only existing system instances are used (external mode) and bundled startup is unavailable.",
                "目前版本未隨附 Everything 或缺少授權檔案，僅連線系統現有執行個體（外接模式）；內建啟動無法使用。",
            )
        }
        "搜索本地文件" => ("Search local files", "搜尋本機檔案"),
        "路径" => ("Path", "路徑"),
        _ => return None,
    })
}
