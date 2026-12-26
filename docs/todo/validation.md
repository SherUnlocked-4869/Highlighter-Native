# 待办清单 · 原生实现与验收

2026-12-26 · Windows 11 x64 · [功能清单](../todo-feature-list.md) · [交互原型](preview.html) · [使用说明](../tools-guide.txt#L39-L48) · [交接](../handoff.md)

**当前源码**　原型版本 `5570ddc` 之后，01–19 已接入 Rust、GPUI 和 Win32。程序改动截至 `6542e54`，独立交互测试补充到 `1f35e4a`。工作区版本仍为 0.9.4。最近的 [Setup 0.9.4.2](../progress.md#experience-setup-20261226) 构建号为 `20261226.1929.00002`，不含待办。此轮未制包、安装或启动正式程序，实机体验待确认。

## 建议先试这条路径

1. 准备三行测试文本「复现问题」「修改代码」「回归验证」。在剪贴板历史选这条记录，点「转为待办 → 按顺序做 → 创建 3 项」。打开「接下来」，这三项里应只看到「复现问题」。
2. 到「全部」打开「回归验证」，把截止设为今天。「今天」能看到它，并显示正在等「修改代码」。在「修改代码」完成前不能勾掉「回归验证」。
3. 在「接下来」完成第一项、撤销、再次完成。三项里可做的任务应从第一项变成第二项，再回到第一项，最后是第二项。第三项应始终留在「今天」。
4. 只清掉刚才创建的测试剪贴板记录，重开待办。核对任务和先后关系，完成第二项，应能开始第三项。

[交互测试](../../apps/ui/src/todo/fixture.rs)从已选文字进入预览开始，完成上述界面操作后重新创建测试窗口并读回内存中的任务。剪贴板历史读取与独立文件保存各有单独的测试。真实来源窗口、历史清理和重启后的联合结果仍需实机确认。

## 逐项对照

| 编号 | 入口与行为 | 关键实现和核对点 |
|---|---|---|
| 01 | 工作区 → 待办清单。默认「接下来」，另有今天、收件箱、全部。点行展开详情 | [导航](../../apps/ui/src/home/navigation.rs)和[页面](../../apps/ui/src/todo/page.rs)。可用内容宽度达到 716 时左右分栏，较窄时用抽屉。进入时创建待办页面，离开时释放。Ctrl+K 搜功能，Ctrl+F 搜当前待办 |
| 02 | 托盘右键、快捷操作或自选快捷键打开快记。页内按 N，回车保存，Esc 取消，也可连续录入 | [独立窗口](../../apps/ui/src/todo/desktop.rs)和[交接](../../apps/host/src/todo/runtime/exchange.rs)。全局键默认留空，保留 Ctrl+K。输入法组合时不提交，保存成功后才请求返回原窗口 |
| 03 | 划词栏 → 待办。选文可改，确认后创建 | [划词动作](../../crates/platform-win/src/selection.rs)和[传递](../../apps/host/src/tools/relay.rs)。沿用当前选文和排除规则，保留「收录」。正文不进入启动命令行 |
| 04 | 剪贴板历史选定文字、链接、详情选文或合并结果转入 | [历史转入](../../apps/ui/src/clipboard/task_transfer.rs)。复核条目与来源，拒绝已失效或被排除的记录。只对完整的 HTTP(S) 地址提供网页关联，转入不写系统剪贴板 |
| 05 | 待办 → 转为待办 → 截图识字。也可用截图工具栏、识字校对或贴图的相应动作 | [框选和分发](../../apps/host/src/surface.rs)、[识字校对](../../apps/host/src/surface/ocr/proof.rs)。专用框选跳过截图历史和自动复制，不触发翻译。只把核对过的文字交给待办 |
| 06 | 存为一条、逐行拆分、按顺序做。可去掉无关行、合并断行、调序和整批撤销 | [校对器](../../apps/ui/src/todo/import/draft.rs)和[创建逻辑](../../apps/host/src/todo/import.rs)。粘贴多行或超长标题先预览。默认首行作标题，余文进备注。拆分跳过空行，串联时后一项依赖前一项 |
| 07 | 管理清单、星标、备注、移动、手动拖动排序、搜索、完成、重开及回收站 | [任务命令](../../apps/ui/src/todo/action.rs)和[保存流程](../../apps/ui/src/todo/session.rs)。无清单归收件箱。每窗保留最近一次可撤销操作，其他窗口改了内容后旧撤销失效。永久删除不可撤销 |
| 08 | 详情 → 添加关系。多个前置全部完成且到达可做时间，才可以开始 | [关系编辑](../../apps/host/src/todo/edit.rs)和[详情](../../apps/ui/src/todo/detail.rs)。循环时提示涉及的任务。删除前置前列出受影响的后续，含回收站内记录。确认只解开对应关系，不连带删除 |
| 09 | 接下来 → 筛选。按截止远近分组，支持只看星标和「近 7 天（含逾期）」 | [可做判定与分组](../../apps/host/src/todo/query.rs)和[列表](../../apps/ui/src/todo/timeline.rs)。近七天从今天算起，包含逾期。等待中可查看原因。折叠、搜索及滚动复用任务状态 |
| 10 | 加入今天、可做时间、截止时间、提醒四项独立 | [日期选择](../../apps/ui/src/todo/planner.rs)和[时间规则](../../apps/host/src/todo/clock.rs)。只填截止日期按当天 23:59 处理。已逾期和今天到期的任务即使还在等待也可见。过往计划未完成列入待重新安排 |
| 11 | 提醒时间到后由宿主通知。点击查看，按状态完成或延后 10 分钟 | [计划](../../apps/host/src/todo/runtime/reminders/plan.rs)和[宿主调度](../../apps/host/src/todo/runtime/reminders.rs)。按最近时刻唤醒，重开、恢复和调钟时重新判断。错过的多条合并，游戏模式暂缓。可选隐藏标题 |
| 12 | 设置 → 数据与备份。独立勾选待办，预览数量后恢复。支持更换数据目录 | [存储](../../apps/host/src/todo/store.rs)、[备份验证](../../apps/host/src/settings/data/backup/todo_tests.rs)及[迁移握手](../../apps/host/src/settings/data/restart.rs)。保存失败保留输入。旧备份缺少待办或库为空时保留当前任务 |
| 13 | 任务详情 → 设置重复。可按日、工作日、周、月或完成后间隔重复，可跳过和结束 | [日历计算](../../apps/host/src/todo/repeat.rs)和[连续实例](../../apps/host/src/todo/series.rs)。保留月末锚点、已编辑的后续和历史。稍后提醒只改本次，重开不重复生成 |
| 14 | 输入「明天下午三点交稿 #工作」建议截止和标签。「10分钟后提醒我喝水」只设提醒 | [离线识别](../../apps/host/src/todo/recognize.rs)和[输入预览](../../apps/ui/src/todo/editor.rs)。按最后一次改字时刻解析。可点「保留原文」。歧义时间、网址片段和问题编号保留原文 |
| 15 | 桌面小窗可置顶、拖动、调整大小、切换今天和接下来、添加或完成任务 | [小窗](../../apps/ui/src/todo/desktop.rs)和[本地文件监听](../../apps/host/src/todo/runtime/watch.rs)。最小 300 × 224。关窗保留任务。再次呼出时检查窗口是否还在当前工作区 |
| 16 | 筛选 → 保存当前筛选，更多操作 → 多选任务。批量改期、加入今天、移动或完成 | [筛选菜单](../../apps/ui/src/todo/menus.rs)和[批量处理](../../apps/host/src/todo/batch.rs)。支持一项多标签，可组合单个标签、清单、星标、近期和关键词。全选包含折叠项。先预览，有一项失败就整批不写入 |
| 17 | 详情增删、勾选子步骤并查看进度，按需转为独立任务。多选可存为模板 | [详情操作](../../apps/ui/src/todo/detail.rs)和[模板](../../apps/host/src/todo/import.rs)。创建新任务时保留模板中的先后关系与顺序，清除完成状态、旧提醒和外部引用 |
| 18 | 关联截图历史、录屏标记、网页或本地文件。点「回到来源」或解除关联 | [引用校验](../../apps/host/src/todo/ingress.rs)和[只读预览](../../apps/ui/src/todo/source.rs)。查看对应截图版本或录屏标记时刻的画面，在资源管理器定位文件。来源失效时保留任务，不另存附件 |
| 19 | 更多操作 → 回顾与导出。选日期和清单，可滚动查看全部，复制 Markdown 或导出 CSV | [回顾窗口](../../apps/ui/src/todo/report.rs)和[导出](../../apps/host/src/todo/export.rs)。区间内完成、跳过、计划或到期的任务，加上当前所有等待和逾期任务。排除回收站。同名 CSV 另取文件名，写 UTF-8 BOM 并处理公式前缀 |

## 数据边界

- **保存与重试**　数据目录下 `Todo-v1/tasks.bin` 使用当前 Windows 用户的 DPAPI 保护，按版本校验并原子替换。保存前核对内容，自动合并提醒回执。遇到真实编辑冲突时保留草稿，先核对新内容再重试。每库最多 50,000 项，文件不超过 32 MiB。一次转入最多 500 项，标题最多 180 字。跨进程转入文字最多 32,768 个 UTF-16 码元，过长需分段。
- **备份与恢复**　目录与 `.hnbackup` 两种备份均默认不选待办。勾选后涵盖任务、完成记录、回收站、清单、模板、筛选和已保存的引用。恢复含内容的待办库会整体替换。恢复或迁移前先保存草稿。拒绝重启或请求失效时释放保护，避免之后无法保存。
- **提醒送达**　完全退出期间不弹通知。交给 Windows 的通知可能被系统设置抑制。单条通知默认可显示标题，可在「更多操作 → 通知隐藏任务标题」更改。退出补写仅针对原文件和对应版本。若文件被替换、版本改变或持续占用，补写会跳过，重开后该提醒可能再次出现。
- **导出与分享**　导出省略备注、来源和关联路径字段。标题、清单名和标签仍可能包含敏感文字。复制 Markdown 会按用户操作写入剪贴板，若生成期间剪贴板已被其他操作修改则放弃写入。CSV 是普通明文文件。

## 本轮验证

| 检查 | 结果及范围 |
|---|---|
| 工作区单元测试 | Debug、Release 各 **994 项通过、0 失败**，通过项逐名比对一致。宿主库 574 项、主界面 279 项、其余目标合计 141 项。默认忽略分别为 33、36 项，差异是 3 个 Release 专项计时 |
| 构建与静态分析 | 全部目标 `cargo check`、测试编译和工作区 Release 构建通过。Clippy 退出码 0，仓库有既有警告。按相对 `5570ddc` 的 Rust 变更行和诊断主位置比对，变更行没有命中。启动产品的 [lifecycle](../../apps/host/tests/lifecycle.rs) 和 [version](../../apps/ui/tests/version.rs) 只编译 |
| [GPUI 交互](../../apps/ui/src/todo/fixture.rs) | 独立 **15 项通过**。使用 TestPlatform、内存库和测试剪贴板。以模拟主窗容器承载真实待办控件，检查 680 × 450 至 2000 × 1100 的 8 种内容布局，以及最小小窗、快记、弹窗焦点、保存失败、顺序转入、撤销、循环阻止和延迟提醒。另检查 1,000 个标签中最后一项可选，回顾列表可滚动到第 121 项 |
| 数据与并发 | 合成样本覆盖[批量操作](../../apps/host/src/todo/batch/tests.rs)的 10,000 和 50,000 项、[存储与提醒回执](../../apps/host/src/todo/store/tests/receipts.rs)、目录和单文件备份往返、并发写入、损坏文件、[重启拒绝和失效](../../apps/host/src/settings/data/restart/tests.rs)。批量数据测试只检查逻辑和结果，未测实机滚动帧率 |
| 安装退出协议 | [构建标识与静态检查](../../tools/setup/test-build-info.ps1)通过。[退出模拟](../../tools/setup/test-host-exit.py) **29 个场景通过**，含未保存待办。只执行隔离的测试进程和模拟宿主 |

工作区结果按库和二进制目标计数。独立 GPUI 测试和退出模拟另外统计。原型图片只表示设计，GPUI 测试没有检查正式窗口的字体光栅化、系统焦点或多屏物理位置。

### 复核命令

在仓库根目录用独立的 PowerShell 7 会话执行。`TEMP` 和 `TMP` 指向本仓库的新目录。工作区使用锁定依赖，默认不运行需要启动产品的集成测试。

```powershell
$sample = (New-Item -ItemType Directory -Path ('.tmp-todo-check-' + [guid]::NewGuid().ToString('N'))).FullName
$env:TEMP = $env:TMP = $sample
cargo check --workspace --all-targets --offline --locked -j 5
cargo test --locked --offline --workspace --lib --bins -j 5 --no-fail-fast -- --test-threads=4
cargo test --workspace --locked --offline --no-run -j 5
cargo clippy --locked --offline --workspace --all-targets --no-deps --message-format=short -j 5
cargo test --release --locked --offline --workspace --lib --bins -j 5 --no-fail-fast -- --test-threads=4
cargo build --offline --locked --release --workspace -j 5
pwsh -NoProfile -File tools/setup/test-build-info.ps1
python -B tools/setup/test-host-exit.py
pwsh -NoProfile -File tools/test-todo-ui.ps1
```

[UI 测试脚本](../../tools/test-todo-ui.ps1)用独立的临时清单启用 `gpui/test-support`，正式工作区不增加这组依赖。首次缺少测试专用依赖时，可用 `pwsh -NoProfile -File tools/test-todo-ui.ps1 -AllowFetch` 准备并测试，随后默认离线执行。本轮用仓库内隔离的临时缓存准备可选依赖后完成离线复核。

## 实机待确认

| 场景 | 通过条件 |
|---|---|
| 快记与中文输入法 | 从其他程序唤起快记，选词回车只结束组合。再次回车只生成一项，原窗口未被替换时恢复焦点。「保存并继续」不离开快记。游戏模式下快捷键按设置暂停 |
| 选文、剪贴板、截图和贴图 | 使用脱敏样本核对来源、取消、保存和撤销。检查划词保留「收录」，已排除应用不转入。专用框选后剪贴板、截图历史和翻译请求不变 |
| 窗口与显示器 | 在深浅色、紧凑模式及不同 DPI 下核对分栏、抽屉和弹窗。小窗移到副屏后断开副屏，再次呼出可见。主窗和小窗互改时不丢草稿 |
| 提醒 | 单条隐藏标题、多条汇总、点击定位、完成、稍后提醒，分别经休眠恢复、游戏模式结束和重启检查。编辑中收到提醒，原输入保留，离开编辑后仍能定位 |
| 来源与导出 | 试用现有截图和短录屏标记，核对版本与时间点。测试文件移走后提示失效。核对 CSV 和 Markdown 的范围、中文、公式前缀与来源字段 |
| 恢复和升级 | 使用隔离测试库分别验证旧备份、空待办库和有内容的备份。确认数量、替换提示、迁移后重开、退出被拒后继续保存，以及升级中的未保存提示。不要用日常数据做覆盖演练 |
