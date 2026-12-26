//! Captions only. Task titles, checklist text, list names and source paths
//! must never be passed through the caption lookup.
use super::Language;

#[rustfmt::skip]
pub(super) fn lookup(key: &str) -> Option<(&'static str, &'static str)> {
    Some(match key {
        "日历" => ("Calendar", "日曆"),
        "列表" => ("List", "列表"),
        "周历" => ("Week", "週曆"),
        "月历" => ("Month", "月曆"),
        "上周" => ("Previous week", "上週"),
        "下周" => ("Next week", "下週"),
        "按计划" => ("Planned", "按計畫"),
        "按截止" => ("Due", "按截止"),
        "计划日期" => ("Plan date", "計畫日期"),
        "未排期" => ("Unplanned", "未排期"),
        "计划日期用来安排工作，不改变截止时间。" => ("Planning a day keeps the deadline unchanged.", "計畫日期用來安排工作，不變更截止時間。"),
        "此日暂无任务" => ("No tasks on this day", "此日暫無任務"),
        "没有未排期任务" => ("All tasks are planned", "沒有未排期任務"),
        "所有任务都有截止时间" => ("All tasks have deadlines", "所有任務都有截止時間"),
        "调整日期" => ("Reschedule", "調整日期"),
        "选中日期" => ("Selected day", "選取日期"),
        "按日期查看" => ("By date", "按日期檢視"),
        "拖动任务到日期上" => ("Drag a task onto a day", "拖曳任務至日期"),
        "任务已更新，请重新拖动" => ("Task changed. Drag it again.", "任務已更新，請重新拖曳"),
        "智能清单" => ("Smart lists", "智慧清單"),
        "智能清单名称" => ("Smart list name", "智慧清單名稱"),
        "新建智能清单" => ("New smart list", "新增智慧清單"),
        "创建智能清单" => ("Create smart list", "建立智慧清單"),
        "编辑智能清单" => ("Edit smart list", "編輯智慧清單"),
        "删除智能清单" => ("Delete smart list", "刪除智慧清單"),
        "确认删除" => ("Confirm deletion", "確認刪除"),
        "仅移除这组规则，保留所有任务。" => ("Remove these rules and keep every task.", "僅移除這組規則，保留所有任務。"),
        "满足全部" => ("Match all", "符合全部"),
        "满足任一" => ("Match any", "符合任一"),
        "未完成任务" => ("Open tasks", "未完成任務"),
        "点击条件可依次切换为包含、排除和不限。" => ("Click a rule to include, exclude, then clear it.", "按一下條件可依序切換為包含、排除和不限。"),
        "关键词" => ("Keyword", "關鍵字"),
        "标题、备注或标签" => ("Title, notes or tag", "標題、備註或標籤"),
        "完整标签名" => ("Exact tag", "完整標籤名稱"),
        "已星标" => ("Starred", "已加星號"),
        "可立即做" => ("Ready", "可立即做"),
        "计划今天" => ("Planned today", "計畫今天"),
        "计划已过" => ("Plan passed", "計畫已過"),
        "今天截止" => ("Due today", "今天截止"),
        "未来七天截止" => ("Due in 7 days", "未來七天截止"),
        "有提醒" => ("Has reminder", "有提醒"),
        "重复任务" => ("Repeating", "重複任務"),
        "有步骤" => ("Has steps", "有步驟"),
        "有前置" => ("Prerequisites", "有前置"),
        "有来源" => ("Has source", "有來源"),
        "已保存智能清单" => ("Smart list saved", "已儲存智慧清單"),
        "已删除智能清单，任务保留" => ("Smart list deleted. All tasks kept.", "已刪除智慧清單，任務保留"),
        "智能清单已更改，请重新打开。" => ("Smart list changed. Reopen it to edit.", "智慧清單已變更，請重新開啟。"),
        "智能清单名称需为 1 到 48 个字符。" => ("Use 1 to 48 characters for the smart list name.", "智慧清單名稱需為 1 到 48 個字元。"),
        "请至少设置一个智能清单条件。" => ("Add at least one rule.", "請至少設定一個智慧清單條件。"),
        "智能清单条件重复或无效，请检查标签和关键词。" => ("Duplicate or invalid rules. Check your tag and keyword.", "智慧清單條件重複或無效，請檢查標籤和關鍵字。"),
        "最多可创建 32 个智能清单。" => ("You can create up to 32 smart lists.", "最多可建立 32 個智慧清單。"),
        "智能清单名称或编号无效、重复。" => ("Invalid or duplicate smart list name or ID.", "智慧清單名稱或編號無效、重複。"),
        "智能清单已不存在。" => ("This smart list no longer exists.", "智慧清單已不存在。"),
        "多次提醒" => ("Reminders", "多次提醒"),
        "定时提醒" => ("Fixed time", "定時提醒"),
        "提前提醒" => ("Before due", "提前提醒"),
        "添加提醒" => ("Add reminder", "新增提醒"),
        "移除提醒" => ("Remove reminder", "移除提醒"),
        "截止时" => ("At deadline", "截止時"),
        "提前时间" => ("Lead time", "提前時間"),
        "已提醒" => ("Sent", "已提醒"),
        "已推迟" => ("Snoozed", "已推遲"),
        "等待截止时间" => ("Needs deadline", "等待截止時間"),
        "设置截止时间" => ("Set deadline", "設定截止時間"),
        "分钟" => ("Min", "分鐘"),
        "小时" => ("Hours", "小時"),
        "天" => ("Days", "天"),
        "固定时间不会随截止时间改变。" => ("Fixed reminders stay at the selected time when a deadline changes.", "固定時間不會隨截止時間變更。"),
        "此处只设置单次提醒，其他提醒可在多次提醒中管理。" => ("This sets one reminder. Manage additional times in Reminders.", "此處只設定單次提醒，其他提醒可在多次提醒中管理。"),
        "暂时无法提醒" => ("Paused", "暫時無法提醒"),
        "提前提醒随截止时间调整。相同时间只提醒一次。" => ("Advance alerts follow the deadline. Matching times notify once.", "提前提醒隨截止時間調整。相同時間只提醒一次。"),
        "暂无截止时间，规则将暂停。" => ("This rule will pause until a deadline is set.", "暫無截止時間，規則將暫停。"),
        "这个时间已过，保存后会尽快提醒。" => ("This time has passed. You will be notified after saving.", "這個時間已過，儲存後會儘快提醒。"),
        "请选择提醒日期和时间。" => ("Choose a reminder date and time.", "請選擇提醒日期和時間。"),
        "提醒已更改，请重新打开。" => ("Reminder changed. Open it again.", "提醒已變更，請重新開啟。"),
        "请输入非负整数，最多提前 365 天。" => ("Use a whole number from zero up to 365 days in advance.", "請輸入非負整數，最多提前 365 天。"),
        "每项任务最多设置 10 个提醒。" => ("Up to 10 reminders per task.", "每項任務最多設定 10 個提醒。"),
        "该提醒时间已存在。" => ("This reminder already exists.", "該提醒時間已存在。"),
        "提前时间不能超过 365 天。" => ("Lead time cannot exceed 365 days.", "提前時間不能超過 365 天。"),
        "提醒时间无效或超出可用日期范围。" => ("Invalid reminder or date out of range.", "提醒時間無效或超出可用日期範圍。"),
        // Workspace, quick entry and desktop list
        "待办清单" => ("Tasks", "待辦清單"),
        "快记待办" => ("Quick add task", "快記待辦"),
        "输入一条任务，回车保存并返回原窗口" => ("Add a task and press Enter to return to the previous window", "輸入一項任務，按 Enter 儲存並返回原視窗"),
        "Ctrl+K 用于主窗搜索，请为快记待办选择其他快捷键" => ("Ctrl+K opens main window search. Choose a different shortcut for adding tasks.", "Ctrl+K 用於主視窗搜尋，請為快記待辦選擇其他快速鍵"),
        "新建待办" => ("New task", "新增待辦"),
        "框选后在本机识字并预览待办    Esc 取消" => ("Select an area for local OCR and a task preview    Esc to cancel", "框選後在本機辨識文字並預覽待辦    Esc 取消"),
        "创建待办" => ("Create task", "建立待辦"),
        "编辑待办" => ("Edit task", "編輯待辦"),
        "快速添加任务" => ("Add a task", "快速新增任務"),
        "搜索待办" => ("Search tasks", "搜尋待辦"),
        "搜索标题或备注" => ("Search titles or notes", "搜尋標題或備註"),
        "接下来" => ("Up next", "接下來"),
        "收件箱" => ("Inbox", "收件匣"),
        "等待中" => ("Waiting", "等待中"),
        "回收站" => ("Trash", "資源回收筒"),
        "我的清单" => ("My lists", "我的清單"),
        "桌面待办" => ("Desktop tasks", "桌面待辦"),
        "桌面小窗" => ("Mini list", "桌面小視窗"),
        "未能更改置顶状态" => ("Could not change the always-on-top setting", "無法變更置頂狀態"),
        "正在读取待办…" => ("Loading tasks…", "正在讀取待辦…"),
        "待办已保存" => ("Task saved", "待辦已儲存"),
        "操作已完成" => ("Done", "操作已完成"),
        "撤销本次转入" => ("Undo import", "復原本次匯入"),
        "今日完成" => ("Done today", "今日完成"),
        "撤销上次操作" => ("Undo last action", "復原上次操作"),
        "关闭提示" => ("Dismiss", "關閉提示"),
        "放弃未保存的内容？" => ("Discard unsaved changes?", "放棄未儲存的內容？"),
        "当前草稿还没有保存。放弃后无法恢复。" => ("Your draft is unsaved. Discarding it cannot be undone.", "目前草稿尚未儲存。放棄後無法復原。"),
        "放弃草稿" => ("Discard draft", "放棄草稿"),
        "继续编辑" => ("Keep editing", "繼續編輯"),
        "保存并继续" => ("Save and add another", "儲存並繼續"),
        "继续快记" => ("Quick add another", "繼續快記"),
        "稍后提醒时间无效，请重新设置提醒。" => ("Invalid snooze time. Set the reminder again.", "稍後提醒時間無效，請重新設定提醒。"),
        "整理" => ("Organize", "整理"),
        "整理后创建" => ("Organize and create", "整理後建立"),
        "整理并继续" => ("Organize and continue", "整理並繼續"),
        "已填写的备注会附在每一项后。" => ("Your notes will be appended to each task.", "已填寫的備註會附在每一項後。"),
        "该清单已被移除，请重新选择。" => ("This list was removed. Choose another list.", "此清單已被移除，請重新選擇。"),

        // Empty states and date groups
        "没有符合条件的任务" => ("No matching tasks", "沒有符合條件的任務"),
        "其余任务还在等待" => ("Other tasks are waiting", "其餘任務還在等待"),
        "还没有待办" => ("No tasks yet", "還沒有待辦"),
        "今天暂时没有安排" => ("Nothing planned for today", "今天暫時沒有安排"),
        "收件箱已清空" => ("Inbox is empty", "收件匣已清空"),
        "没有未完成的任务" => ("All caught up", "沒有未完成的任務"),
        "没有等待中的任务" => ("No tasks waiting", "沒有等待中的任務"),
        "还没有完成记录" => ("No completed tasks yet", "還沒有完成記錄"),
        "回收站是空的" => ("Trash is empty", "資源回收筒是空的"),
        "在下方输入任务，回车添加" => ("Type a task below and press Enter", "在下方輸入任務，按 Enter 新增"),
        "已逾期" => ("Overdue", "已逾期"),
        "等待前置" => ("Waiting on tasks", "等待前置任務"),
        "未到可做时间" => ("Not yet available", "未到可做時間"),
        "仍在等待" => ("Still waiting", "仍在等待"),
        "未归类" => ("Unassigned", "未分類"),
        "已标星" => ("Starred", "已加星號"),
        "其他任务" => ("Other tasks", "其他任務"),
        "今天到期" => ("Due today", "今天到期"),
        "待重新安排" => ("To reschedule", "待重新安排"),
        "今天计划" => ("Planned today", "今天計畫"),
        "明天到期" => ("Due tomorrow", "明天到期"),
        "未来几天" => ("Coming days", "未來幾天"),
        "更晚" => ("Later", "更晚"),
        "无截止日期" => ("No due date", "無截止日期"),
        "未完成" => ("Open", "未完成"),
        "可做" => ("Ready", "可開始"),

        // Task details and dependencies
        "选择任务" => ("Select task", "選擇任務"),
        "重新打开" => ("Reopen", "重新開啟"),
        "查看等待原因" => ("Why this task is waiting", "查看等待原因"),
        "完成任务" => ("Complete task", "完成任務"),
        "取消星标" => ("Unstar", "取消星號"),
        "标星" => ("Star", "加上星號"),
        "星标" => ("Starred", "星號"),
        "任务详情" => ("Task details", "任務詳細資料"),
        "更多任务操作" => ("More task actions", "更多任務操作"),
        "关闭详情" => ("Close details", "關閉詳細資料"),
        "编辑标题和备注" => ("Edit title and notes", "編輯標題和備註"),
        "添加备注…" => ("Add notes…", "新增備註…"),
        "所属清单" => ("List", "所屬清單"),
        "重复" => ("Repeat", "重複"),
        "原链接" => ("Original link", "原始連結"),
        "先后关系" => ("Dependencies", "先後關係"),
        "添加关系" => ("Link tasks", "新增關係"),
        "可直接开始，或为任务指定前置" => ("Ready to start. Add prerequisites if needed.", "可直接開始，也可為任務指定前置任務"),
        "解除关系" => ("Unlink", "解除關係"),
        "解除先后关系？" => ("Remove dependencies?", "解除先後關係？"),
        "解除关系并删除此项" => ("Unlink and delete", "解除關係並刪除此項"),
        "永久删除任务？" => ("Delete this task permanently?", "永久刪除任務？"),
        "选择前置任务" => ("Choose prerequisites", "選擇前置任務"),
        "保存关系" => ("Save links", "儲存關係"),
        "子步骤" => ("Checklist", "子步驟"),
        "新增子步骤" => ("Add step", "新增子步驟"),
        "添加子步骤" => ("Add step", "新增子步驟"),
        "转为独立任务" => ("Make a task", "轉為獨立任務"),
        "删除步骤" => ("Delete step", "刪除步驟"),
        "网址" => ("URL", "網址"),
        "恢复任务" => ("Restore task", "還原任務"),
        "永久删除" => ("Delete forever", "永久刪除"),
        "回到来源" => ("Go to source", "前往來源"),
        "打开原链接" => ("Open original link", "開啟原始連結"),
        "关联文件" => ("Link file", "關聯檔案"),
        "复制任务" => ("Duplicate task", "複製任務"),
        "删除任务" => ("Delete task", "刪除任務"),
        "名称或任务标题" => ("Name or task title", "名稱或任務標題"),
        "任务标题" => ("Task title", "任務標題"),
        "备注" => ("Notes", "備註"),
        "添加补充说明（可选）" => ("Add notes (optional)", "新增補充說明（選填）"),
        "时间" => ("Time", "時間"),
        "标签或间隔" => ("Tags or interval", "標籤或間隔"),
        "标签，用空格分隔" => ("Tags, separated by spaces", "標籤，以空格分隔"),
        "搜索其他任务" => ("Search other tasks", "搜尋其他任務"),
        "没有匹配的任务" => ("No matching tasks", "沒有相符的任務"),
        "保留原文" => ("Keep original text", "保留原文"),
        "添加" => ("Add", "新增"),

        // Dates, repeats and alerts
        "不重复" => ("Never", "不重複"),
        "每天" => ("Daily", "每天"),
        "周一至周五" => ("Weekdays", "週一至週五"),
        "每周" => ("Weekly", "每週"),
        "每月" => ("Monthly", "每月"),
        "可做时间" => ("Available from", "可做時間"),
        "随时" => ("Any time", "隨時"),
        "截止时间" => ("Due", "截止時間"),
        "无截止" => ("No due date", "無截止"),
        "提醒" => ("Reminder", "提醒"),
        "待办提醒" => ("Task reminders", "待辦提醒"),
        "查看任务" => ("View task", "查看任務"),
        "查看前置" => ("Prerequisites", "查看前置任務"),
        "10 分钟后提醒" => ("Snooze 10 min", "10 分鐘後提醒"),
        "设置提醒" => ("Set reminder", "設定提醒"),
        "设置重复" => ("Set repeat", "設定重複"),
        "跳过本次" => ("Skip this time", "略過本次"),
        "结束重复" => ("Stop repeating", "結束重複"),
        "完成后按间隔重复" => ("Repeat after completion", "完成後按間隔重複"),
        "间隔天数" => ("Days between tasks", "間隔天數"),
        "固定日历沿用原定时间。按间隔重复从本次完成时计算。改动适用于当前和以后各次。" => ("Calendar repeats keep the original schedule. Intervals start when you finish a task. Changes apply to this and future occurrences.", "依日曆重複會沿用原定時間。按間隔重複從本次完成時計算。變更適用於本次和之後各次。"),
        "明天" => ("Tomorrow", "明天"),
        "后天" => ("In two days", "後天"),
        "下周一" => ("Next Monday", "下週一"),
        "10 分钟后" => ("In 10 min", "10 分鐘後"),
        "下个月" => ("Next month", "下個月"),
        "上个月" => ("Previous month", "上個月"),
        "可做时间控制何时出现在「接下来」。" => ("This time determines when the task appears in Up next.", "可做時間決定何時顯示在「接下來」。"),
        "提醒独立于截止时间，清除后不再提醒。" => ("Reminders are separate from due dates. Clear this time to turn the reminder off.", "提醒與截止時間分開設定，清除後不再提醒。"),
        "只选日期时，当天结束后才会逾期。" => ("With a date only, the task becomes overdue the following day.", "只選日期時，當天結束後才會逾期。"),
        "截止日期" => ("Due date", "截止日期"),
        "加入今天" => ("Plan for today", "加入今天"),
        "改期" => ("Reschedule", "改期"),
        "移动" => ("Move", "移動"),

        // Lists, filters and bulk changes
        "新建清单" => ("New list", "新增清單"),
        "创建清单" => ("Create list", "建立清單"),
        "编辑清单" => ("Edit list", "編輯清單"),
        "删除清单" => ("Delete list", "刪除清單"),
        "移到收件箱并删除清单" => ("Move tasks to Inbox and delete list", "移到收件匣並刪除清單"),
        "清单名称" => ("List name", "清單名稱"),
        "清单颜色" => ("List color", "清單顏色"),
        "筛选" => ("Filter", "篩選"),
        "排序" => ("Sort", "排序"),
        "只看星标" => ("Starred only", "只看星號"),
        "近 7 天（含逾期）" => ("Next 7 days + overdue", "近 7 天（含逾期）"),
        "按清单筛选" => ("Filter by list", "依清單篩選"),
        "常用筛选" => ("Saved filters", "常用篩選"),
        "保存当前筛选" => ("Save filter", "儲存目前篩選"),
        "清除筛选" => ("Clear filters", "清除篩選"),
        "全部清单" => ("All lists", "所有清單"),
        "还没有保存的筛选" => ("No saved filters yet", "還沒有已儲存的篩選"),
        "删除筛选" => ("Delete filter", "刪除篩選"),
        "编辑标签" => ("Edit tags", "編輯標籤"),
        "多选任务" => ("Select tasks", "多選任務"),
        "通知隐藏任务标题" => ("Hide titles in notifications", "通知隱藏任務標題"),
        "按截止时间" => ("Due date", "依截止時間"),
        "按清单" => ("List", "依清單"),
        "星标优先" => ("Starred first", "星號優先"),
        "手动排序" => ("Manual order", "手動排序"),
        "全选" => ("Select all", "全選"),
        "全不选" => ("Clear selection", "取消全選"),
        "批量整理" => ("Bulk edit", "批次整理"),
        "批量改期" => ("Reschedule tasks", "批次改期"),
        "预览改动" => ("Preview changes", "預覽變更"),
        "确认批量改动" => ("Confirm bulk changes", "確認批次變更"),
        "确认改动" => ("Confirm changes", "確認變更"),
        "修改截止时间" => ("Change due date", "修改截止時間"),
        "全部完成" => ("Complete all", "全部完成"),
        "移动到清单" => ("Move to list", "移至清單"),
        "存为模板" => ("Save as template", "存為範本"),
        "保存模板" => ("Save template", "儲存範本"),
        "任务模板" => ("Task templates", "任務範本"),
        "删除模板" => ("Delete template", "刪除範本"),
        "在任务详情或批量整理中选择「存为模板」，下次即可重用步骤和先后关系。" => ("Choose Save as template in task details or bulk edit to reuse checklists and dependencies.", "在任務詳細資料或批次整理中選擇「存為範本」，下次即可重用步驟和先後關係。"),

        // Capture, clipboard and recording imports
        "解除来源关联" => ("Unlink source", "解除來源關聯"),
        "粘贴文本" => ("Paste text", "貼上文字"),
        "录屏标记" => ("Recording markers", "錄影標記"),
        "选中文字后，也可点划词栏的「待办」。" => ("You can also select text and click To-do on the selection toolbar.", "選取文字後，也可點選劃詞工具列的「待辦」。"),
        "核对并编辑文字" => ("Review and edit text", "核對並編輯文字"),
        "填写待办，或粘贴多行文字…" => ("Type a task or paste several lines…", "填寫待辦，或貼上多行文字…"),
        "存为一条" => ("One task", "存為一項"),
        "逐行拆分" => ("One per line", "逐行拆分"),
        "按顺序做" => ("In sequence", "依序完成"),
        "首行作为标题，余下内容放进备注。" => ("The first line becomes the title. The rest go into notes.", "首行作為標題，其餘內容放入備註。"),
        "每个勾选行创建一项，空行自动跳过。" => ("Create a task for each selected line. Blank lines are skipped.", "每個勾選行建立一項，自動略過空行。"),
        "按勾选行串联，完成上一步再做下一步。" => ("Link selected lines in order. Finish each task to unlock the next.", "依勾選行串連，完成上一步再做下一步。"),
        "并入上行" => ("Merge up", "併入上行"),
        "保留原地址" => ("Keep URL", "保留原網址"),
        "关联截图" => ("Link capture", "關聯截圖"),
        "仅保存引用，不复制图片" => ("Save a link without copying the image", "只儲存參照，不複製圖片"),
        "关联标记" => ("Link marker", "關聯標記"),
        "关联来源" => ("Link source", "關聯來源"),
        "只保存勾选的内容" => ("Save selected content only", "只儲存勾選的內容"),
        "内容已改变，请重新选择行。" => ("The text changed. Select the lines again.", "內容已變更，請重新選擇行。"),
        "已经是第一行。" => ("Already the first line.", "已經是第一行。"),
        "已经是最后一行。" => ("Already the last line.", "已經是最後一行。"),
        "请先将两行同时勾选或取消勾选。" => ("Select both lines or clear both first.", "請先同時勾選或取消勾選兩行。"),
        "请填写内容并勾选要保存的文字。" => ("Enter text and select what to save.", "請填寫內容並勾選要儲存的文字。"),
        "每次最多创建 500 项，请分批保存。" => ("Save at most 500 tasks at a time.", "每次最多建立 500 項，請分批儲存。"),
        "文字超过 32,768 字或含无效字符，请编辑后再试。" => ("Remove invalid characters or shorten the text to 32,768 characters.", "文字超過 32,768 字或含無效字元，請編輯後再試。"),
        "原截图已变更或无法访问，请刷新截图历史" => ("The capture changed or is unavailable. Refresh capture history.", "原截圖已變更或無法存取，請重新整理截圖記錄"),
        "来源引用无效" => ("Invalid source link", "來源參照無效"),
        "原截图已清理、变更或无法访问" => ("The original capture was removed, changed or is unavailable", "原截圖已清除、變更或無法存取"),

        // Review and export
        "回顾与导出" => ("Review and export", "回顧與匯出"),
        "请选择起止日期" => ("Select start and end dates", "請選擇起迄日期"),
        "无法新建 CSV，请选择可写的目录" => ("Cannot create the CSV. Choose a writable folder.", "無法新增 CSV，請選擇可寫入的資料夾"),
        "同名文件过多，请更换导出目录" => ("Too many files have this name. Choose another folder.", "同名檔案過多，請更換匯出資料夾"),
        "当前范围没有可导出的任务" => ("No tasks to export in this range", "目前範圍沒有可匯出的任務"),
        "选择待办回顾保存目录" => ("Choose a folder for the task review", "選擇待辦回顧儲存資料夾"),
        "已复制 Markdown 回顾" => ("Markdown review copied", "已複製 Markdown 回顧"),
        "近 30 天" => ("Last 30 days", "近 30 天"),
        "逾期完成" => ("Completed late", "逾期完成"),
        "已逾期，仍在等待" => ("Overdue and waiting", "已逾期，仍在等待"),
        "当前范围暂无任务" => ("No tasks in this range", "目前範圍暫無任務"),
        "不导出备注、关联文件和来源信息。" => ("Exports exclude notes, linked files and source details.", "不匯出備註、關聯檔案和來源資訊。"),

        // Acknowledgements and validation
        "已创建待办" => ("Task created", "已建立待辦"),
        "已保存修改" => ("Changes saved", "已儲存修改"),
        "已复制任务" => ("Task duplicated", "已複製任務"),
        "已完成任务" => ("Task completed", "已完成任務"),
        "已重新打开" => ("Task reopened", "已重新開啟"),
        "已跳过本次" => ("Occurrence skipped", "已略過本次"),
        "已移到回收站" => ("Moved to Trash", "已移至資源回收筒"),
        "已恢复任务" => ("Task restored", "已還原任務"),
        "已永久删除" => ("Deleted permanently", "已永久刪除"),
        "已调整手动排序" => ("Order updated", "已調整手動排序"),
        "已添加前置任务" => ("Prerequisite added", "已新增前置任務"),
        "已解除关系" => ("Dependency removed", "已解除關係"),
        "已新建清单" => ("List created", "已新增清單"),
        "已更新清单" => ("List updated", "已更新清單"),
        "清单已删除，任务已移入收件箱" => ("List deleted. Tasks moved to Inbox.", "清單已刪除，任務已移至收件匣"),
        "请输入筛选名称" => ("Enter a filter name", "請輸入篩選名稱"),
        "这个名称已经用过了" => ("This name is already in use", "此名稱已經使用過"),
        "已保存筛选" => ("Filter saved", "已儲存篩選"),
        "筛选已不存在" => ("Filter no longer exists", "篩選已不存在"),
        "已移除筛选" => ("Filter removed", "已移除篩選"),
        "通知将隐藏标题" => ("Notifications will hide titles", "通知將隱藏標題"),
        "通知将显示标题" => ("Notifications will show titles", "通知將顯示標題"),
        "已删除模板" => ("Template deleted", "已刪除範本"),
        "子步骤已变更" => ("The checklist has changed", "子步驟已變更"),
        "已转为独立任务" => ("Step converted to a task", "已轉為獨立任務"),
        "找不到此任务" => ("Task not found", "找不到此任務"),
        "找不到这项待办" => ("Task not found", "找不到這項待辦"),
        "任务已发生变化，请刷新后重试" => ("The task changed. Refresh and try again.", "任務已變更，請重新整理後再試"),
        "请先选择任务" => ("Select tasks first", "請先選擇任務"),
        "只能整理未完成的任务" => ("Only open tasks can be edited together", "只能整理未完成的任務"),
        "请填写任务标题" => ("Enter a task title", "請填寫任務標題"),
        "这项任务已在别处修改。请保留需要的文字，取消后重新打开核对。" => ("Another window edited this task. Keep any text you need, cancel, then reopen it to review.", "此任務已在別處修改。請保留需要的文字，取消後重新開啟核對。"),
        "请同时选择日期" => ("Select a date too", "請同時選擇日期"),
        "提醒需要具体时间，例如 09:30" => ("Set a reminder time such as 09:30", "提醒需要具體時間，例如 09:30"),
        "请先确认批量改期范围" => ("Confirm which tasks to reschedule", "請先確認批次改期範圍"),
        "请输入有效的间隔天数" => ("Enter a valid number of days", "請輸入有效的間隔天數"),
        "请填写子步骤" => ("Enter a step", "請填寫子步驟"),
        "请选择要执行的操作" => ("Choose an action", "請選擇要執行的操作"),
        "暂时无法监听待办变化，切回窗口时会刷新" => ("Automatic refresh is unavailable. Return to this window to refresh.", "暫時無法監聽待辦變更，切回視窗時會重新整理"),
        "其他窗口已更新清单，当前输入已保留，请核对后再保存" => ("Another window updated the list. Your text is kept. Review it before saving.", "其他視窗已更新清單，目前輸入已保留，請核對後再儲存"),
        "处理完当前草稿后会打开提醒或指定的任务" => ("Finish this draft to open the reminder or task", "處理完目前草稿後會開啟提醒或指定的任務"),
        "此任务已处理或已被移除" => ("This task is already handled or removed", "此任務已處理或已被移除"),
        "待办尚未读取完成，请稍后重试" => ("Tasks are still loading. Try again shortly.", "待辦尚未讀取完成，請稍後再試"),

        // Local storage, restore and transfer errors
        "待办文件损坏或当前 Windows 账户无法读取，原文件已保留。" => ("The task file is damaged or unreadable by this Windows account. The original is unchanged.", "待辦檔案損毀，或目前的 Windows 帳戶無法讀取，已保留原檔。"),
        "待办数据目录不可用。请检查目录权限，不能使用链接或网络位置。" => ("Check permissions on the task folder. Links and network locations are unsupported.", "待辦資料夾無法使用。請檢查權限，不能使用連結或網路位置。"),
        "未能保存待办，请检查磁盘空间或数据目录权限。" => ("Could not save tasks. Check free disk space and folder permissions.", "未能儲存待辦，請檢查磁碟空間或資料夾權限。"),
        "待办文件超过 32 MiB，未覆盖原文件。" => ("The task file exceeds 32 MiB. The original is unchanged.", "待辦檔案超過 32 MiB，未覆寫原檔。"),
        "待办已在其他窗口更改，请刷新后重试。" => ("Tasks changed in another window. Refresh and try again.", "待辦已在其他視窗變更，請重新整理後再試。"),
        "此版本不支持该待办数据格式，原文件已保留。" => ("This version cannot read the task format. The original is unchanged.", "此版本不支援該待辦資料格式，已保留原檔。"),
        "待办文件缺失、版本不兼容或无法校验，未更改原目录。" => ("The task file is missing, incompatible or unverifiable. The original folder is unchanged.", "待辦檔案遺失、版本不相容或無法驗證，未變更原資料夾。"),
        "待办正在保存，请稍后重试。" => ("Tasks are being saved. Try again shortly.", "待辦正在儲存，請稍後再試。"),
        "待办文件正在使用或无法读取，请稍后重试。" => ("The task file is in use or unreadable. Try again shortly.", "待辦檔案正在使用中或無法讀取，請稍後再試。"),
        "转为待办的文字为空或超过长度限制" => ("The text is empty or too long to import", "轉為待辦的文字空白或超過長度限制"),
        "无法打开待办窗口，请稍后重试" => ("Could not open the task window. Try again shortly.", "無法開啟待辦視窗，請稍後再試"),
        "已打开多个待办窗口，请先关闭部分窗口" => ("Close a task window before opening another", "已開啟多個待辦視窗，請先關閉部分視窗"),
        "待办窗口启动失败，请重试" => ("The task window could not start. Try again.", "待辦視窗啟動失敗，請再試一次"),
        "待办自动刷新不可用，请重新打开窗口" => ("Automatic task updates are unavailable. Reopen the window.", "待辦自動重新整理無法使用，請重新開啟視窗"),
        "托盘暂时无响应，请稍后重试" => ("The tray is not responding. Try again shortly.", "系統匣暫時沒有回應，請稍後再試"),

        // Task and dependency rules
        "请输入有效日期，例如 2026-12-27" => ("Enter a valid date such as 2026-12-27", "請輸入有效日期，例如 2026-12-27"),
        "请选择 00:00 至 23:59 之间的时间" => ("Choose a time from 00:00 to 23:59", "請選擇 00:00 至 23:59 之間的時間"),
        "这项任务已不存在或已移到回收站。" => ("This task no longer exists or is in Trash.", "此任務已不存在或已移至資源回收筒。"),
        "所属清单已不存在。" => ("This list no longer exists.", "所屬清單已不存在。"),
        "待办编号已满。" => ("No more task IDs are available.", "待辦編號已滿。"),
        "一次最多创建 500 项，任务总数不超过 50,000 项。" => ("Create up to 500 tasks at once and 50,000 in total.", "一次最多建立 500 項，任務總數不超過 50,000 項。"),
        "请使用完成、重新打开或回收站操作更改任务状态。" => ("Use Complete, Reopen or Trash to change a task’s status.", "請使用完成、重新開啟或資源回收筒操作變更任務狀態。"),
        "前置任务不能重复。" => ("Choose each prerequisite only once.", "前置任務不能重複。"),
        "任务不能依赖自己。" => ("A task cannot depend on itself.", "任務不能依賴自己。"),
        "已有关联。" => ("These tasks are already linked.", "已建立關聯。"),
        "最多选择 500 项前置任务。" => ("Choose up to 500 prerequisites.", "最多選擇 500 項前置任務。"),
        "这项关系已被解除。" => ("This dependency has been removed.", "此關係已被解除。"),
        "此项仍有后续任务，请确认是否解除关系。" => ("Other tasks still depend on this one. Confirm whether to unlink them.", "此項仍有後續任務，請確認是否解除關係。"),
        "这项任务不在回收站中。" => ("This task is not in Trash.", "此任務不在資源回收筒中。"),
        "只能彻底删除回收站中的任务。" => ("Only tasks in Trash can be deleted permanently.", "只能永久刪除資源回收筒中的任務。"),
        "请填写 1 至 48 字的清单名称，不能重复或使用「收件箱」。" => ("Choose a unique list name of 1–48 characters. Inbox is reserved.", "請填寫 1 至 48 字的清單名稱，不能重複或使用「收件匣」。"),
        "清单数量已达上限。" => ("List limit reached.", "清單數量已達上限。"),
        "文字超过 32,768 字或包含不支持的字符，请分段处理。" => ("Text exceeds 32,768 characters or contains unsupported characters. Split it into smaller parts.", "文字超過 32,768 字或包含不支援的字元，請分段處理。"),
        "请先填写待办内容。" => ("Enter task details first.", "請先填寫待辦內容。"),
        "模板名称应为 1 至 64 字，不能与已有模板同名。" => ("Choose a unique template name of 1–64 characters.", "範本名稱應為 1 至 64 字，不能與已有範本同名。"),
        "请选择 1 至 500 项任务，最多可保存 500 个模板。" => ("Select 1–500 tasks. You can save up to 500 templates.", "請選擇 1 至 500 項任務，最多可儲存 500 個範本。"),
        "不能重复选择同一任务。" => ("Select each task only once.", "不能重複選擇同一任務。"),
        "模板已不存在。" => ("This template no longer exists.", "範本已不存在。"),
        "模板内的前置任务已丢失。" => ("A prerequisite is missing from this template.", "範本內的前置任務已遺失。"),
        "下一次重复超出可用日期范围，请先结束重复。" => ("The next occurrence is outside the supported date range. Stop repeating first.", "下一次重複超出可用日期範圍，請先結束重複。"),
        "重复间隔至少为一天。" => ("Leave at least one day between occurrences.", "重複間隔至少為一天。"),
        "这项任务没有设置重复。" => ("This task does not repeat.", "此任務沒有設定重複。"),
        "任务已经完成。" => ("Task already completed.", "任務已經完成。"),
        "只能跳过重复任务。" => ("Only recurring tasks can be skipped.", "只能略過重複任務。"),
        "这项任务尚未完成。" => ("This task is still open.", "此任務尚未完成。"),
        "标题不能为空，最多 180 字且不能换行。" => ("Enter a one-line title of up to 180 characters.", "標題不能空白，最多 180 字且不能換行。"),
        "备注超过 65,536 字或包含无效字符。" => ("Notes exceed 65,536 characters or contain invalid characters.", "備註超過 65,536 字或包含無效字元。"),
        "待办来源文字或引用无效，请检查长度。" => ("The source text or link is invalid. Check its length.", "待辦來源文字或參照無效，請檢查長度。"),
        "待办日期须在 1900 至 9999 年之间。" => ("Task dates must be between 1900 and 9999.", "待辦日期須在 1900 至 9999 年之間。"),
        "可做时间不能晚于截止时间。" => ("The start time cannot be after the due time.", "可做時間不能晚於截止時間。"),
        "重复任务设置无效。" => ("Invalid repeat settings.", "重複任務設定無效。"),
        "每项任务最多 64 个标签，每个标签最多 64 字。" => ("Use up to 64 tags per task and 64 characters per tag.", "每項任務最多 64 個標籤，每個標籤最多 64 字。"),
        "每项任务最多 500 个步骤，每步填写 1 至 500 字。" => ("Add up to 500 steps per task and 1–500 characters per step.", "每項任務最多 500 個步驟，每步填寫 1 至 500 字。"),
        "前置任务不能超过 500 项。" => ("A task can have up to 500 prerequisites.", "前置任務不能超過 500 項。"),
        "待办编号缺失或重复。" => ("A task ID is missing or duplicated.", "待辦編號遺失或重複。"),
        "前置任务已不存在。" => ("A prerequisite no longer exists.", "前置任務已不存在。"),
        "不能重复关联前置任务或选择回收站里的任务。" => ("Choose each prerequisite once and exclude tasks in Trash.", "不能重複關聯前置任務或選擇資源回收筒中的任務。"),
        "这些任务会互相等待，请解除循环关系。" => ("These tasks would wait on each other. Remove the circular dependency.", "這些任務會互相等待，請解除循環關係。"),
        "任务、清单、模板或筛选过多，请先整理再保存。" => ("Too many tasks, lists, templates or filters. Remove some before saving.", "任務、清單、範本或篩選過多，請先整理再儲存。"),
        "清单名称或编号无效、重复。" => ("A list name or ID is invalid or duplicated.", "清單名稱或編號無效、重複。"),
        "模板名称或任务数量无效。" => ("Invalid template name or task count.", "範本名稱或任務數量無效。"),
        "已保存的筛选条件无效或指向已移除的清单。" => ("A saved filter is invalid or refers to a removed list.", "已儲存的篩選條件無效或指向已移除的清單。"),

        // Dialogs and source previews
        " · 以手填截止为准" => (" · Using your due date", " · 以手動填寫的截止時間為準"),
        "以下后续任务会保留，只解除它们与此项的先后关系。" => ("The following tasks will stay. Only their dependency on this task will be removed.", "會保留以下後續任務，只解除它們與此項的先後關係。"),
        "永久删除后不能撤销。" => ("Permanent deletion cannot be undone.", "永久刪除後無法復原。"),
        "筛选名称" => ("Filter name", "篩選名稱"),
        "加入今天，保留原截止时间" => ("Plan for today and keep due dates", "加入今天，保留原截止時間"),
        "标记为已完成" => ("Mark complete", "標記為已完成"),
        "清除截止时间" => ("Clear due date", "清除截止時間"),
        "模板名称" => ("Template name", "範本名稱"),
        "仅保留选中任务之间的先后关系，不复制完成状态。" => ("Keeps links between selected tasks and resets completion status.", "僅保留所選任務之間的先後關係，不複製完成狀態。"),
        "无法定位当前窗口" => ("Cannot locate this window", "無法定位目前視窗"),
        "关联本地文件" => ("Link local file", "關聯本機檔案"),
        "所有文件" => ("All files", "所有檔案"),
        "无法选择文件，请稍后重试。" => ("Could not select a file. Try again shortly.", "無法選擇檔案，請稍後再試。"),
        "文件路径过长" => ("File path too long", "檔案路徑過長"),
        "无法读取文件路径" => ("Cannot read file path", "無法讀取檔案路徑"),
        "仅支持完整的 HTTP 或 HTTPS 网址" => ("Enter a full HTTP or HTTPS URL", "僅支援完整的 HTTP 或 HTTPS 網址"),
        "无法使用默认浏览器打开网址。" => ("Could not open the URL in the default browser.", "無法使用預設瀏覽器開啟網址。"),
        "文件已无法定位。" => ("The file can no longer be located.", "已找不到此檔案。"),
        "无法在资源管理器中定位文件。" => ("Could not locate the file in File Explorer.", "無法在檔案總管中找到檔案。"),
        "来源引用无效，待办仍保留。" => ("The source link is invalid. Your task is unchanged.", "來源參照無效，待辦仍保留。"),
        "无法显示原片画面" => ("Cannot display the recorded frame", "無法顯示原始錄影畫面"),
        "原片画面过大，无法预览" => ("The recorded frame is too large to preview", "原始錄影畫面過大，無法預覽"),
        "已关闭预览" => ("Preview closed", "已關閉預覽"),
        "无法显示该截图" => ("Cannot display this capture", "無法顯示此截圖"),
        "正在定位来源…" => ("Locating source…", "正在定位來源…"),
        "仅保存引用" => ("Save a link only", "僅儲存參照"),
        "文件已移动、删除或无法访问" => ("File moved, deleted or inaccessible", "檔案已移動、刪除或無法存取"),
        "仅支持本地磁盘上的普通文件" => ("Choose a regular file on a local drive", "僅支援本機磁碟上的一般檔案"),
        "录屏标记已删除，或原片已变更、移动或无法访问" => ("The marker was removed or the recording changed, moved or is unavailable", "錄影標記已刪除，或原始錄影已變更、移動或無法存取"),
        _ => return None,
    })
}

/// Only format the known message wrappers. Keep dependency paths and task
/// titles verbatim, even if a user title also matches a translated caption.
pub(super) fn message(key: &str, language: Language) -> Option<String> {
    let en = match language {
        Language::Simplified => return None,
        Language::English => true,
        Language::Traditional => false,
    };
    if let Some(names) = key.strip_prefix("这些任务会互相等待，不能添加。") {
        return Some(if en {
            format!("This link would create a circular dependency. {names}")
        } else {
            format!("這些任務會互相等待，無法新增。{names}")
        });
    }
    if let Some(title) = key
        .strip_prefix('「')
        .and_then(|s| s.strip_suffix("」仍在等待，未完成任何任务"))
    {
        return Some(if en {
            format!("“{title}” is waiting. No tasks were completed.")
        } else {
            format!("「{title}」仍在等待，未完成任何任務")
        });
    }
    if let Some(name) = key
        .strip_prefix("写入失败，")
        .and_then(|s| s.strip_suffix(" 可能不完整。请检查磁盘空间后重试。"))
    {
        return Some(if en {
            format!("Write failed. {name} may be incomplete. Check free disk space and try again.")
        } else {
            format!("寫入失敗，{name} 可能不完整。請檢查磁碟空間後再試。")
        });
    }
    if let Some(path) = key.strip_prefix("已导出 ") {
        return Some(if en {
            format!("Exported to {path}")
        } else {
            format!("已匯出 {path}")
        });
    }
    let (prefix, count) = key.split_once(' ')?;
    let (count, suffix) = count.split_once(' ')?;
    let count = count.parse::<u32>().ok()?;
    let (english, traditional) = match (prefix, suffix) {
        ("已创建", "项待办") => ("Tasks created", "已建立待辦"),
        ("已完成，解锁", "项") => ("Completed · Tasks unlocked", "已完成，解鎖任務"),
        ("已从模板创建", "项") => ("Created from template", "已從範本建立"),
        ("已保存", "项流程") => ("Tasks saved to template", "已存為範本"),
        ("已改期", "项") => ("Tasks rescheduled", "已改期"),
        ("已加入今天", "项") => ("Planned for today", "已加入今天"),
        ("已完成", "项") => ("Tasks completed", "已完成"),
        ("已移动", "项") => ("Tasks moved", "已移動"),
        _ => return None,
    };
    Some(if en {
        format!("{english} · {count}")
    } else {
        format!("{traditional} {count} 項")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_and_task_actions_are_searchable_across_languages() {
        for key in [
            "待办清单",
            "快记待办",
            "继续快记",
            "整理",
            "整理后创建",
            "整理并继续",
            "已填写的备注会附在每一项后。",
            "该清单已被移除，请重新选择。",
            "所有文件",
            "框选后在本机识字并预览待办    Esc 取消",
            "转为待办",
            "接下来",
            "今天",
            "收件箱",
            "全部",
            "等待中",
            "已完成",
            "回收站",
            "新建清单",
            "按顺序做",
            "桌面小窗",
            "选择前置任务",
            "待重新安排",
            "加入今天",
            "任务模板",
            "回顾与导出",
            "放弃草稿",
            "待办提醒",
            "10 分钟后提醒",
            "通知隐藏任务标题",
            "待办已在其他窗口更改，请刷新后重试。",
            "待办文件正在使用或无法读取，请稍后重试。",
        ] {
            let (en, tw) = crate::locale::search_names(key).unwrap_or_else(|| panic!("{key}"));
            assert!(!en.trim().is_empty() && !tw.trim().is_empty(), "{key}");
        }
        assert_eq!(crate::locale::search_names("所属清单").unwrap().0, "List");
        assert_eq!(crate::locale::search_names("清单").unwrap().0, "Manifest");
    }

    #[test]
    fn only_known_wrappers_change_and_user_chosen_text_is_preserved() {
        let message_text = "这些任务会互相等待，不能添加。收件箱 → 编辑清单 → 收件箱";
        assert_eq!(message(message_text, Language::Simplified), None);
        for language in [Language::English, Language::Traditional] {
            assert!(
                message(message_text, language)
                    .unwrap()
                    .ends_with("收件箱 → 编辑清单 → 收件箱")
            );
            assert!(
                message("「我的清单」仍在等待，未完成任何任务", language)
                    .unwrap()
                    .contains("我的清单")
            );
            assert!(
                message("已创建 25 项待办", language)
                    .unwrap()
                    .contains("25")
            );
            assert!(message("已创建 示例 项待办", language).is_none());
            assert!(message("今天完成这一项", language).is_none());
        }
    }
}
