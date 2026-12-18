# Highlighter Native 新会话交接

2026-12-17 · `Highlighter-Native` · `main` · Windows 11 x64 · Rust / GPUI 0.3.0 / Win32

## 新会话从这里接手

**2026-12-18 · 下拉框样式统一源码（未制包）**　按用户反馈，搜索窗口底部排序下拉框与录屏工作台下拉框没有和其他地方的下拉框保持一致，参考截图历史页面的「全部来源」。在 `0375a9d` 中让[共用 Picker](../apps/ui/src/home/filter_popup.rs) 对外可见并新增 `sort_button`，复用「全部来源」同款触发器与锚定浮层，仅把尾部指示改为上下双箭头高亮；[搜索窗口](../apps/ui/src/local_search.rs) 排序改用该控件，保留八种排序、字段名、方向高亮与选择恢复，菜单打开时根键处理让位给 Picker、选择后焦点回搜索框；[录屏工作台](../apps/ui/src/home/recording.rs) 的帧率、画质、倒计时、系统音量、麦克风设备、麦克风音量 6 个下拉框改用 `self.picker.button` 并移除原原生弹出菜单，录制剪辑子页未改。`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（29 条既有警告，改动文件无新警告），`git diff --check` 通过；未运行测试、启动应用或制包，23:00 Setup 不含此改动，待用户实机确认。见[本轮记录](progress.md#dropdown-consistency)。

**2026-12-18 23:00 · 含本地搜索窗口外观改动的 0.9.3 x64 Setup 已制包**　按用户「构建setup安装包」要求，在 `54b5627`（代码 `ff5f01b`）上以锁定依赖离线 Release 重新编译 `highlighter-native`，其余四个载荷程序由 Cargo 判定为最新沿用，并运行 `tools/setup/build.ps1 -VerifyPayload` 生成新包：**34,613,623 字节**，SHA-256 `911a4860d8bec1cf2c05eef549280e29d22f92132954b9c44f2fcf1b98ad7acb`。
- 未签名，ProductVersion 0.9.3 / FileVersion 0.9.3.0；7-Zip 解包核对 **16 项载荷哈希** 通过，第三方声明 **294 个 crate、213 份去重文本**，成品摘要与校验文件一致。包含 `ff5f01b` 的本地搜索窗口外观改动与 `d1efd20` 的本地搜索面板闪退修复。制包前已将 22:36 的 `d1efd20` 包原样移存 `dist/history/0.9.3-d1efd20/`（含同名 `.sha256`）。本次构建未运行测试/CI、未安装、未启动应用、未推送；实机效果待用户自行安装确认。见[最近交付和安装说明](#最近交付和安装说明)。

**2026-12-18 · 本地搜索窗口外观反馈源码（后已随 23:00 Setup 入包）**　按用户附图反馈，在 `ff5f01b` 移除搜索框右侧的关闭叉（Esc 关闭与输入框内清空仍保留），并将底部排序改为「修改时间」等当前字段名加上、下双箭头排序图标：升序高亮上箭头、降序高亮下箭头；点击仍打开原来的八种排序菜单，按名称/路径/大小排序时显示对应字段名。`cargo check -p highlighter-native --bin highlighter-native --offline` 通过；未启动、测试或制包，22:36 的 0.9.3 Setup 不含此改动，待用户实机确认。见[本轮记录](progress.md#local-search-appearance)。

**2026-12-18 22:36 · 含本地搜索闪退修复的 0.9.3 x64 Setup 已制包**　按用户「构建setup安装包」要求，在 `d1efd20`（文档 `8966948`）上以锁定依赖离线 Release 构建主窗、宿主、划词工具栏、电量读取器与独立 OCR，并运行 `tools/setup/build.ps1 -VerifyPayload` 生成新包：**34,605,885 字节**，SHA-256 `982679025bb70d6be29110d60d04c737cb021d702b934fb6806de2d7a88a7e59`。
- 未签名，ProductVersion 0.9.3 / FileVersion 0.9.3.0；7-Zip 解包核对 **16 项载荷哈希** 通过，第三方声明 **294 个 crate、213 份去重文本**，成品摘要与校验文件一致。包含 `d1efd20` 的本地搜索面板闪退修复。制包前已将 22:15 的 `1c3310a` 包原样移存 `dist/history/0.9.3-1c3310a/`。本次构建未运行测试/CI、未安装、未启动应用、未推送；实机效果待用户自行安装确认。见[最近交付和安装说明](#最近交付和安装说明)。

**2026-12-18 · 本地搜索面板有结果时闪退修复源码（修复轮）**　在 `1c3310a` 之后以 `d1efd20` 修复[独立搜索面板](../apps/ui/src/local_search.rs)：同步 `render_row` 直接借用当前 `&Search`，不再在构行时通过弱引用重读正在渲染的实体；弱引用仅留给后续行内事件回调。分页、图标、高亮、选择、拖放和预览路径保持原样。修复轮仅做源码静态核对与 `git diff` 检查，未编译、未运行测试、未启动应用、未打包或推送；随后已按用户要求编译并入包，见上条。待用户安装含 `d1efd20` 的版本后，按[修复记录与判断标准](local-search-crash-handoff.md#修复完成的判断标准)确认首行/新结果与图标重绘、超过 30 条分页、切换排序/分类/匹配路径、快速改词/清空/零命中/失败及选择/预览/拖放操作。

**2026-12-18 · 新实机反馈，已定位（定位轮）**　独立本地搜索输入后显示「搜索中」，随后窗口退出。19:55 和 22:15 两版 0.9.3 的三份崩溃转储均指向首行渲染时重复读取正在更新的 `Search` 实体。见[本地搜索闪退交接、最小修改和验收标准](local-search-crash-handoff.md)。定位轮仅定位和写文档，尚未修复或制包；修复与当前状态见上条。

**2026-12-18 22:15 · 导航及样式改造已制成 0.9.3 x64 Setup**　用户要求构建安装包。源码 `1c3310a` 包含首批、续批和两处编译修复。下方两段“未制包”为开发时状态。已核对包内全部 16 项和成品 SHA-256，19:55 的同名安装包已归档。见[最近交付和安装说明](#最近交付和安装说明)。未执行安装、应用启动或界面与性能测试，用户自行安装。

**2026-12-18 · 导航改造续批，源码未制包**　按用户要求继续完成样式统一、搜索定位和动效。已接入复杂页面的控件定位、独立面板主题、弹层退场、列表和保存反馈。见[续批范围、取舍和验收点](progress.md#navigation-followup)。下方首批记录的相关开发待办已推进，以续批记录为准。未编译、测试、启动应用、采样或制包。19:55 的 0.9.3 安装包和现有安装均保持原样。优先跟进用户实机反馈，测试、演示及交付继续遵循本仓库授权边界。

**2026-12-18 · 主窗导航和样式首批开发，未制包**　用户要求按[菜单与视觉方案](navigation-redesign/README.md)开始开发。主窗、四组设置、搜索定位、托盘命名、共用配色与部分动效已写入源码。见[开发进度和待办](progress.md#navigation-implementation)。下方 19:55 的 0.9.3 包不含这些改动。未编译、测试、启动应用或做性能采样。上次副屏授权不延续。后续优先处理用户新反馈，再继续完成复杂设置定位、列表与弹窗状态和剩余动效。

**2026-12-18 19:55 · 已修复已安装版的外设电量空白，0.9.3 x64 已重新制包**　用户反馈 17:31 版一个外设都未读出，明确允许本次在副屏实机验证。已复现读取器崩溃，修复后在副屏看到迈从 A7 V2 Ultra+ 和 K87S 的电量，点击后约 0.76 秒两张卡片均已显示，手动刷新可用。DJI 接收器电量接口缺驱动，未修改驱动。详见[实机记录](progress.md#peripheral-battery-repair)和[安装包](#最近交付和安装说明)。未替用户安装，安装后的表现待用户确认。本次授权仅用于此次修复。

**2026-12-18 17:31 · 此前 0.9.3 Windows x64 安装包已归档**　按用户要求用 `98745ff` 制包，包含下文的[外设电量协议合并](progress.md#peripheral-battery-union)、独立读取器及[录屏修复](progress.md#recording-flicker-mp4)。以下「源码未入包」为制包前的历史状态。已核对包内 16 项文件和成品校验值，未启动、安装或读取实机电量。用户自行安装，显示效果和加载速度待反馈。见[最近交付和安装说明](#最近交付和安装说明)。

**2026-12-18 · 外设电量按两仓库并集接入，源码未入包**　用户要求按 Octans 和 X-Battery 支持的设备合并电量读取，保持只读和紧凑圆环。已接入独立的 `highlighter-battery.exe`、分批显示、限时回收和安装脚本。后续获授权集中制包时，同步构建 `highlighter-battery` 的 Release 程序，安装脚本会附带该程序的 GPL 源码及许可。详见[来源、范围及待确认项](progress.md#peripheral-battery-union)。本轮未编译、测试、运行、打包或推送，原 0.9.3 安装包没有这些更改。

**2026-12-18 · 录屏标注与播放闪烁、默认 MP4、结束后控制条残留，源码未入包**　用户实机反馈标注时和播放时均有闪烁，编辑器打开后控制条仍置顶，要求原片默认改为 MP4。已改为标注离屏合成、预览整帧替换、打开编辑器前销毁录制浮层。全屏、区域、窗口原片统一使用 MP4（libx264，有声时用 AAC），旧 WebM 仍可打开和恢复。见[改动及待确认项](progress.md#recording-flicker-mp4)。版本仍为 0.9.3，16:17 安装包不含本轮修复。未编译、测试、启动应用、打包或推送，修复效果待实机确认。

**2026-12-18 · 外设电量扩展至多品牌，源码未入包**　按用户要求对照 Octans、X-Battery 的接口匹配和电量报文，在 `dbb3f60` 接入标准 HID、电量接收器、游戏手柄及 XInput。保留现有蓝牙和 DJI 路径。仍只展示名称、类型和圆环读数。参见[多品牌适配范围](progress.md#peripheral-battery-multibrand)。未编译、测试、读取本机外设、启动应用、重打包或推送。下方 16:17 的 0.9.3 Setup 含此前的设备电量页，不含本轮扩展。

**2026-12-18 16:17 · 设备电量已纳入 0.9.3 Windows x64 安装包**　用户要求自行安装查看圆环效果和加载速度。此次按 `7bac605` 的程序源码构建，另更新随包使用说明。入口在「工具箱 → 设备电量」，只显示外设名称、类型和电量。首次分路读取，15 秒内复用结果，手动刷新跳过缓存。迈从和 DJI Mic Mini 2 的具体适配条件见[进度记录](progress.md#peripheral-battery)。已核对安装包和包内文件，未运行应用、读取本机外设、安装或做功能测试，实际效果待用户确认。见[安装说明](#最近交付和安装说明)。

**2026-12-18 · 录屏工作台、控制条和剪辑对照原版继续开发，已随 16:17 版入包**　用户要求先对齐录屏功能、界面与交互，暂时不用测试和打包。自 `4a4d692` 起至 `40f4adf` 已接入按需麦克风检查、录制中分路静音与实时标注、内置有声播放、全宽编辑视图、多段剪辑与草稿、原片帧贴图、停顿剪辑、画布与手动局部放大、视频和 GIF 导出选项。见[本轮功能与边界](progress.md#recording-editor-alignment)及[操作说明](tools-guide.txt)。

上述录屏改动已随本次安装包交付，录制效果、音画同步、剪辑预览和导出仍待实机确认。下文有关「未入包」、静音预览和系统播放器的描述对应较早提交。当前的「播放」在内置编辑器中播放，「播放原片」才调用系统播放器。

**尚有差异**　编辑器复用主窗，未独立开窗。实时绘制仅支持全屏与区域录制。尚未接入原版的指针与快捷键事件轨、点击波纹、自动放大建议和快捷键提示的预览与导出。静音剪辑依据原片音频，无法结合鼠标活动排除无声演示。没有新增全局按键监听。未处理 FFmpeg 与 Everything 随包分发或其他模块。

### 较早的录屏工作记录

**2026-12-18 · 录屏实机反馈修复，源码未入包**　用户反馈录制范围难辨、功能条异常、结果提示不明显，屏幕与窗口选取、历史布局偏离原版。在 `b5190d0` 之后将边框与控制条移到宿主，统一暂停和停止，按实际保存结果显示通知并定位本次项目。工作台按原版的模式、目标、声音、参数、保存位置、历史顺序重排。见[修复范围与待确认项](progress.md#recording-feedback)。旧文中的独立控制条进程、控制条隐藏降级和两份历史列表仅描述历史实现。

版本仍为 0.9.3，既有 `82a8ca9` Setup 未更新。仅做源码核对和差异检查，未编译、未运行应用或测试、未打包，用户尚未实机确认。剪辑页提供静音画面预览，原片有声播放调用系统播放器。

**最新修复 · 录屏、区域录制与录屏设置页对照原版修复（2026-12-18，未入包）**　按用户反馈对照原版补齐并修复：播放器快捷键（空格/←→/Esc）在标注输入框、主页搜索框聚焦时不再抢占输入，标注输入框回车可添加标注（输入法组合中不触发），关闭播放器、切换项目、离开录屏页、开始录制或删除当前项目素材时取消进行中的导出并忽略旧任务结果；录屏工作台新增「区域录制」模式（从本页开始后打开截图选区，沿用当前设置并在工具栏点击「区域录制」启动，记录上次模式）、保存目录选择/恢复默认目录、麦克风输入设备枚举与选择（WASAPI 按设备 ID 采集，缺失时提示并保留其余音轨）、项目模式/分辨率元数据展示、状态搜索定位与「保存位置」高亮；控制条加宽并显示倒计时剩余秒数，新增「丢弃录制」二次确认后删除本次临时素材且不更新上次成功路径；录制项目索引改为 `MoveFileExW` 原子替换并在未取得互斥锁时不写回；导出生成的 `*-export.webm` 不再被登记为历史录制或最近录制。**未启动应用、未实机验证、未运行测试或打包；仅离线编译检查。**
**前一项源码 · P2-1 原版数据迁移与备份兼容（2026-12-18，未入包）**　数据设置导入新增来源分类，区分 Native 目录备份、账户绑定的 `.hnbackup` 与普通原版 `.zip` 备份；`.hnbackup` 继续走现有 DPAPI/密码恢复流程，不绕过账户绑定。新增只读原版 ZIP 预览/导入：自解析 ZIP32 中央目录，列出支持项、冲突项与跳过项及原因（加密条目、非 PNG、路径不安全、损坏/超限、ZIP64/压缩方式等），确认后把普通 ZIP 中的 PNG 截图转为 Native 截图历史条目（生成确定性文件名与缩略图，冲突跳过），失败或取消回滚本次新建文件，原 ZIP 与原版数据不被修改。原版加密容器 `.hlbackup.zip` 安全拒绝并说明暂不解密；原版设置/数据库/工程等非 PNG 内容列为跳过项。提交 `0bd13b4`；详见[本轮记录](#p2-1-legacy-backup-delivery)与 [progress](progress.md)。**下一项 P2-2 多语言收尾。**
**前一项源码 · P1-8 用量页面与备份（2026-12-18，未入包）**　用量页价格表改为行内编辑（点击单价行或编辑按钮就地修改、保留草稿与编辑基线、按字段校验模型/生效日期/单价并高亮错误），改价继续按生效日期逐日重估；覆盖状态新增来源日志总大小、Native 数据库大小、具体本地时区名与相对扫描时间；补充全局键盘操作提示与小时热力图方向键导航；导入文件按 8 MiB UTF-16 边界检查并本地化报告/存储/重叠等错误。备份新增可选「用量统计」模块，仅包含账本（`usage.json`/`.bak`）与导入快照（`snapshots.json`），明确排除原始 CLI 会话日志；恢复按文件替换不合并，未选择时数据目录迁移仍保留用量文件。提交 `31f7df2`；详见[本轮记录](#p1-8-usage-page-backup-delivery)与 [progress](progress.md)。
**前一项源码 · P1-7 用量增量与统计口径（2026-12-18，未入包）**　用量扫描为 Codex/DSH 纯换行 JSONL 日志增加持久化追加游标（`FileCursor`：字节偏移、前缀首/中/尾 4 KiB 指纹窗口与完整解析检查点）：Codex 按字节偏移续读新增行，DSH 按序号游标跳过重复/回放记录并续读，追加时仅读取新增行与指纹窗口；截断、替换、尾部未换行、压缩日志或检查点失效时回退整文件重建贡献，重复刷新命中缓存不重复计费。解析检查点保留累计差值、会话活跃时间、工具/技能调用与去重状态。继承口径核对并明确：DSH seed 区段、`inherited` 事件与低序号记录在总账与明细统一排除（总账=明细=seed 后新增用量），Codex fork 重放前缀按原规则跳过；补追加/截断/替换/重复与继承口径离线单测。提交 `4096e08`；详见[本轮记录](#p1-7-usage-incremental-delivery)与 [progress](progress.md)。
**前一项源码 · P1-6 文档公式与长截图编辑（2026-12-18，未入包）**　文档 Markdown 公式判定改为纯金额/数字不再误判为公式（`$12$`、`$3.14$` 等保留原文），混合段落行内公式与行内/围栏代码样例保持正确分类并补离线单测；公式源码区新增「复制源码」，预览失败时仍可复制完整输入并提示。本地识字行框裁剪到已确认选区内，各源图按真实索引重映射，多图来源编号保留、文本变动后不沿用旧行位置。历史记录开放长截图编辑（菜单「编辑」可见）：可从历史进入长截图编辑、追加修订并重开，保留原图与独立副本机制。提交 `3220837`；详见[本轮记录](#p1-6-doc-formula-long-edit-delivery)与 [progress](progress.md)。
**前一项源码 · P1-5 OCR、长图和表格（2026-12-18，未入包）**　本机 OCR 行输出新增阅读顺序归一化：跨接缝重复行按框重叠/文本包含去重，竖排高窄行按列右起、列内自上而下，横排识别通栏行分隔并在垂直重叠的栏间按左栏到右栏排序，保留原图坐标与 Paddle/Windows 回退。表格还原按高单元格纵向重叠与水平跨列切分生成 `row_span`/`col_span` 并写入 XLSX `mergeCells`。提交 `299e9cb`；详见[本轮记录](#p1-5-ocr-table-delivery)与 [progress](progress.md)。
**前一项源码 · P1-4 时间线、剪辑与导出（2026-12-18，未入包；部分完成）**　项目编辑记录新增 `EditData`（裁剪起止/静音/音量）并与原片分离保存，重开项目自动恢复；播放器新增裁剪范围高亮与设起终点、预览裁剪、静音/音量循环、MP4/WebM/GIF 格式选择、保存编辑记录与导出（FFmpeg 核对 libx264/aac、libvpx/libvorbis、gif；`-ss/-t`+volume/静音输出到新的 `原名-export` 文件，绝不覆盖原片；进度/取消/失败清理），并限制播放器快捷键仅空格/左右/Esc 且不采集输入内容。提交 `273e791`；详见[本轮记录](#p1-4-edit-export-delivery)与 [progress](progress.md)。**未完成：标注、鼠标效果、空闲片段建议、分轨音频编辑。**
**前一项源码 · P1-3 录制项目历史与回放（2026-12-18，未入包）**　新增 `recording-projects.json` 项目索引（稳定 ID、原素材关联、时长、音轨、状态、编辑记录、移除标记），旧 WebM 自动登记；录制成功/中断/恢复写入项目，支持定位、移除记录（保留文件）、恢复记录、删除素材（二次确认）、文件缺失提示；FFmpeg 生成项目缩略图与 PNG 图像流，内置播放器支持播放/暂停、前进/后退 5 秒、进度条点击/拖动定位（每次定位销毁旧会话避免旧帧），离开页面或开始录制即停止。提交 `401958f`；详见[本轮记录](#p1-3-projects-delivery)与 [progress](progress.md)。
**前一项源码 · P1-2 内置 Everything（2026-12-18，未入包，资源未确认）**　按需启动逻辑已接入：仅当不存在任何 Everything IPC 窗口、设置开关开启且程序目录/`tools` 同时有 `Everything.exe`（或 `everything.exe`）与非空 `Everything-LICENSE.txt` 时，以 `-instance HighlighterNative -minimized` 启动自有实例；已有实例始终优先，失败/通信异常不重复启动，宿主退出只关闭自管实例。`Status.bundled_available` 按资源真实状态返回；设置页缺资源时明确显示外接模式并禁用内置开关，搜索面板等待内置实例出现后继续就绪轮询。**Everything 二进制与再分发许可材料未提供，当前 `bundled_available=false`，仅外接模式。** 提交 `55848e8`；详见[本轮记录](#p1-2-everything-delivery)与 [progress](progress.md)。
**前一项源码 · P1-1 本地搜索体验（2026-12-18，未入包）**　独立搜索面板补齐逐文件 Shell 图标（可见行按需加载并缓存；宿主 `SHGetFileInfoW` 转 PNG）、文件拖出（OLE `CF_HDROP`，仅文件，目录不拖）、`复制文件` 到剪贴板、Markdown 块渲染与代码行号预览、AVIF 经 WIC 解码转 PNG（失败回退元数据）。新增[拖放模块](../apps/ui/src/file_drag.rs)与三语提示。提交 `7882e0c`；详见[本轮记录](#p1-1-search-delivery)与 [progress](progress.md)。**下一项 P1-2 内置 Everything。**
**前一项源码 · P0-5 FFmpeg 随包分发准备（2026-12-18，未入包）**　`find_ffmpeg` 改为探测程序目录/`tools`/PATH 候选的 `libvpx` 与 `libvorbis` 能力：缺 VP8 或音频缺 Vorbis 返回 `ERROR_ENCODER_VPX`/`ERROR_ENCODER_VORBIS` 具体提示，保留 PATH 兼容与无声录制；`build.ps1`、`collect-notices.ps1`、NSIS 增加可选清单 `tools/setup/ffmpeg-resources.json`（校验版本/许可/来源/哈希/声明后随包并纳入第三方声明与卸载），清单缺失时保持当前不随包行为。**分发资源仍未确认，当前安装包不内置 FFmpeg**；详见[本轮记录](#ffmpeg-delivery)与 [progress](progress.md)。详见[本轮记录](#ffmpeg-delivery)。
**前一项源码 · P0-4 异常收尾与素材恢复（2026-12-18，未入包）**　临时视频/音频改写到输出目录 `.recording/<时间戳>` 隐藏子目录，临时文件不进最近录制；WGC 采帧与编码器等待可在停止时快速回收（编码器 5 秒超时后结束进程），FFmpeg stderr 识别磁盘满（`ERROR_DISK`）。停止后区分主动取消、窗口中断与失败；有帧失败时把会话素材保留到 `.recovery`，失败不改上次成功路径；空闲时工作台提供「中断录制恢复」，恢复用 FFmpeg 混音/重封装另写 `<原名>-recovered.webm`，崩溃 WAV 以副本修复头部，原素材不覆盖。提交 `030b8bd`；详见[本轮记录](#recovery-delivery)。
**前一项源码 · P0-3 全局快捷键与控制条（2026-12-18，未入包）**　`KEY_COMMANDS` 追加「开始/停止录制」与「暂停/继续录制」（原有编号不变），默认未绑定，沿用设置页改键/清除/冲突提示；`MOD_NOREPEAT` 加按键仍按下校验避免按住连续切换。录制引擎新增 `toggle()`/`show_bar()` 与内存控制条区域记录；托盘按阶段显示取消/停止/正在停止并禁用停止中操作，活动会话可重开控制条；工作台新增「显示控制条」，准备阶段显示「取消录制」；修正快捷命令返回状态包覆盖主窗状态的问题。提交 `fb8cfb7`；详见[本轮记录](#shortcut-bar-delivery)。
**前一项源码 · P0-2 麦克风与混音（2026-12-18，未入包）**　接入默认输入设备（麦克风）采集与系统声音/麦克风双路混音：新增 `audio_microphone`（默认关闭）、`audio_system_gain`/`audio_microphone_gain`（50–200%），支持无声、仅系统声、仅麦克风与混音；FFmpeg 将保留音轨重采样到 48 kHz 立体声、按轨增益、`amix` 混合与 `alimiter` 限幅后编码 Vorbis，视频流复制；视频与音轨共用 `ActiveClock` 扣除暂停。采集/混音/合并失败时逐级回退保留可用视频，状态显示实际保留音轨与具体警告；工作台新增麦克风开关、双路音量、状态提示与三语文案。提交 `e226d23`；详见[本轮记录](#mic-mix-delivery)。
**前一项源码 · P0-1 窗口录制（2026-12-18，未入包）**　工作台可切换「录制显示器 / 录制窗口」、枚举并选择顶层窗口；宿主经 WGC `CreateForWindow` 采集原 HWND，倒计时后复核，窗口移动仍跟随。窗口最小化自动暂停并提示、还原后可继续；关闭/隐藏、尺寸变化或显示亲和性受限时结束并保存已录内容，再显示具体错误；不会改录桌面或其他窗口。提交 `591fdc5`、`93d77d4`；详见[本轮记录](#window-recording-delivery)。

**前一项源码 · P2-2 多语言收尾（2026-12-18，未入包）**　补全语言表 170 余条宿主底层错误与状态提示（AI 验证/HTTP/OCR 翻译/流式生成/设置存储、用量扫描与价格、截图历史/目录/修订、拆图与图像处理、剪贴板收录/解释、设置保存与录制项目等）以及本地搜索、用量、录屏缺失文案；新增 `tr_error` 解析带 HTTP 状态码、错误码、Codex 会话路径与自定义功能名的格式化错误，并接入答案、模型/向导/编辑器、提示词、用量、文档识别、剪贴板、截图历史、代理与拆图等显示路径；状态消息改存稳定提示键并在渲染时翻译，修复用量页自定义区间/导入/加载/清除提示在简体模式显示 `config.usage.*` 原始键；本地搜索默认分类名随语言更新且保留已编辑输入，原版 ZIP 预览摘要与自定义功能默认值三语化。语言切换后窗口与宿主托盘、画布、长截图、水印及贴图角标无条件刷新，已打开界面与筛选菜单跟随更新，保留输入内容、OCR 语言与翻译方向。提交 `30abf27`；详见[本轮记录](#p2-2-i18n-delivery)与 [progress](progress.md)。**下一项 P2-3 更新渠道、签名与许可。**
**前一项源码 · P2-3 更新渠道、签名与许可（2026-12-18，未入包）**　新增宿主更新模块与关于页「软件更新」：HTTPS 更新清单（schema 1，字段 `version`/`url`/`sha256`/`size`/`signer`/`notes`，拒绝未知字段，下载地址必须 HTTPS）解析、WinHTTP 无重定向检查（超限/超时）；清单安装包下载到数据目录 `updates/`，使用 `.part` + `Range` 断点续传（服务器忽略 Range 或 416 时从头重下），完成后校验大小、SHA-256、WinVerifyTrust 代码签名与清单证书 SHA-256 指纹，失败删除未完成文件且不安装；关于页可保存/清除更新源、检查、下载校验并发起安装，录制或迁移/备份未完成时暂缓安装并提示；宿主二次校验安装包，安全时优雅退出并在释放单实例互斥锁后以普通方式启动安装程序（不传静默参数，保留手动选目录，不强制重启）。未内置任何发布源或签名密钥/证书，清单必须填写证书指纹，当前未签名构建无法通过签名校验。补齐 `geo-types 0.7.19`（Apache-2.0/MIT，锁定提交 `981be9f`）与 `seahash 4.1.0`（MIT，取自上游补许可提交 `3088c5c9`，锁定提交 `94b632a` 的下一提交）的独立许可文件与 `sources.json` 校验值；`collect-notices.ps1` 输出 284 个 crate、211 份文本，0 项缺失独立许可。提交 `b276cc9`；详见[本轮记录](#p2-3-update-license-delivery)与 [progress](progress.md)。**P0–P2 已完成。**
**最新源码进展 · P1-4 剩余缺口：标注、鼠标高亮、空闲片段建议与分轨音频（2026-12-18，未入包）**　[录制设置](../apps/host/src/settings/recording.rs)新增 `cursor_highlight`（默认关闭），录制时按显示器/窗口（DWM 扩展边框）/区域坐标把鼠标指针换算到帧坐标，在送入编码器前绘制黄色圆环、中心点与柔光边（仅影响下一次录制）；录制完成或恢复时把实际使用的系统/麦克风分轨 WAV 保留到数据目录 `RecordingTracks/<项目键>/`，项目记录 `system_track`/`microphone_track` 路径，删除素材时一并清理。编辑记录扩展标注与分轨静音/音量字段；[内置播放器](../apps/ui/src/home/recording.rs)在有分轨时显示系统/麦克风音轨的音量与静音，支持按当前位置添加时间窗 3 秒的文字标注（最多 20 条、每条 ≤200 字符，列表可删除并在画面下方预览当前标注）、调用 FFmpeg `freezedetect` 分析空闲片段（≥2 秒）并设为裁剪起点/终点（跳过空闲）；导出 `export_project` 支持分轨重采样 48 kHz 立体声/增益/单轨限幅或 `amix`+限幅混音、全部静音时静音输出，文字标注经 `drawtext` 转义并按裁剪范围裁剪时间后叠加（优先微软雅黑/黑体等系统字体，滤镜或字体缺失给出错误），MP4/WebM 使用 `-vf` 或与混音合并的 `filter_complex`，GIF 拼接到原调色板滤镜前；新增 `suggest_idle_segments` 与 `freezedetect` 解析。提交 `82a8ca9`；详见[本轮记录](#p1-4-extras-delivery)与 [progress](progress.md)。**P0–P2 清单项源码均已接入；等待用户实机反馈与外部资源确认（FFmpeg/Everything 分发资源、更新发布源与签名证书）。**
**本轮完成 · [截图工具栏「区域录制」](region-recording-handoff.md)（已纳入 0.9.3 包）**　在同步到的 `b96c8be` 上按专项交接接通普通截图的区域录制闭环：选区启动、标注确认、倒计时、WGC GPU 裁剪、共享控制条/托盘/工作台、保存与最近录制。提交 `b1a7f03`、`1c5aa3e`、`13a8b4b`、`b396a7d`、`186f027`；详见[本轮记录](#region-recording-delivery)。已纳入 2026-12-17 23:38 与 2026-12-18 08:55 重制的 0.9.3 Setup；23:43–23:58 首轮实机验证核心流程通过。**下一步按[开发清单](development-roadmap.md)推进：P0–P2 清单项源码均已接入，等待用户实机反馈与外部资源确认；用户新增实机反馈优先。**
**DeepSeek 接手进展**　已按[交接顺序](deepseek-handoff.md#本地搜索怎么接)接入[本地搜索](deepseek-handoff.md#本地搜索接手记录)源码：设置页、Alt+F 面板、已有 Everything 实例只读查询、分类/排序、打开定位、空格预览分页与三语提示。本地提交见 `7deaa5e`、`4b6021b`、`1d2706a`、`b9fcbdb`、`83317ef`、`139bc71`；**已推送**；已纳入 23:38 与 2026-12-18 重制的 0.9.3 Setup，本地搜索待实机确认。

**视频录制持续接入中（已入 0.9.3 包）**　用户于 2026-12-17 晚解除视频录制排除并两轮要求继续开发。已接入侧栏「录屏」工作台（页号 11）、设置保存与备份、全屏 WGC 采帧 + 本机 FFmpeg WebM、倒计时/开始/停止、**独立置顶控制条（从捕获排除）、暂停继续、托盘暂停/停止、最近录制文件列表、WASAPI 默认播放设备系统声音回环与 mux（失败回退无声）**。提交见 `35beb5f`、`fab836f`、`a3989a2`、`e0f0e7c`、`c49d534`、`ebaa17c`；**已推送，未安装**。随后在本地接入截图工具栏区域录制（`b1a7f03`…`186f027`，未推送，见下）。上述录屏与区域录制均已纳入 23:38 与 2026-12-18 重制的 0.9.3 Setup；P0-1 窗口录制、P0-2 麦克风/混音、P0-3 录制快捷键/控制条重开、P0-4 异常收尾/中断恢复与 P0-5 FFmpeg 探测/可选随包脚本，以及 P1-3 录制项目历史/内置播放器与 P1-4 裁剪/静音/音量/导出见下方记录（源码，未入包）。P1-4 剩余缺口（标注、鼠标高亮、空闲片段建议与分轨音频编辑）已补入源码（见上方新接入记录）；音频暂无输入/输出设备选择；当前仍依赖本机 FFmpeg，安装包未内置编码器。

**最新反馈与源码**　用户反馈用量筛选展开过大、会推开下方卡片，并选定窄柱方案 A。基于同步到的 `0d1776f` 完成[六处悬浮菜单与趋势详情](#usage-chart-update)。用户明确要求小时统计，不需要半小时视图。相关改动已制包，待实机确认。反馈截图未标注具体安装包。

**最近交付为 0.9.3 Windows x64 Setup（2026-12-18 12:46 制包）。**　在 `82a8ca9`（程序源码与随包说明；打包脚本另含修复 `8b37eb2`）上[重新构建](#最近交付和安装说明)：**32,646,110 字节**，SHA-256 `a4cddb3c2ee1ceb98e6ad7efd5fb296dad30ecc4aaec6887b367b54715a3901c`。已含截图工具栏区域录制、本地搜索、录屏工作台/控制条/暂停/系统声音与麦克风混音、录制项目与剪辑导出（含标注、鼠标高亮、空闲片段建议、分轨音频）、OCR 阅读顺序与表格、文档公式与长截图编辑、用量增量与页面备份、原版 ZIP 截图导入、多语言收尾、更新渠道与许可；主窗 12 个目标入口齐全。制包前本机 `dist/` 的 08:55 版 0.9.3 包已移存 `dist/history/0.9.3-183a2c6/`。未签名；FFmpeg 与 Everything 未内置，更新源与签名证书未落实。

**接手提示词**　区域录制尚未完成时使用[专项提示词](region-recording-handoff.md#可直接发给-deepseek)，完成后使用[后续开发提示词](development-roadmap.md#给-deepseek-的接手提示词)。

**本轮推送**　2026-12-17 按用户指令将[悬浮菜单、趋势改版和说明](https://github.com/SherUnlocked-4869/Highlighter-Native/compare/0d1776f...51dd551)和本次交付记录一并推送至 [GitHub main](https://github.com/SherUnlocked-4869/Highlighter-Native/tree/main)。安装包、模型和用户附件留在本机。跳过测试和 CI。下文各版本的「未推送」记录反映当时的状态。不要为换会话重新打包或重复推送。

**此前推送**　2026-12-17 按用户指令将 [0.9.2 之后的 39 个本地提交和交接记录](https://github.com/SherUnlocked-4869/Highlighter-Native/compare/bc22a16...3a7be9e)推送至 [GitHub main](https://github.com/SherUnlocked-4869/Highlighter-Native/tree/main)。其中 14 个提交涉及多图文档、公式和历史副本，25 个涉及本机 OCR、设置和文档格式。本机随后从远端同步了用量页及修复，基线为 `0d1776f`。

**当前范围包括设备电量与录屏。** 设备电量只读外设，不控制设备或显示电脑电池。独立 AI 对话页和独立翻译页继续排除。保留划词翻译、解释与追问、截图翻译、模型设置和翻译代理。

22:15 的安装包使用[新版主窗导航](../apps/ui/src/home/navigation.rs)，主窗 8 个常驻入口，设置分 4 组，包含 14 个设置页和 2 个定位链接。下表为改版前的历史快照，最新安装包见[最近交付和安装说明](#最近交付和安装说明)。

| 状态 | 接手依据 |
|---|---|
| 最近有实机反馈的版本 | [0.9.3 四项实机反馈](#feedback-093)（2026-12-17）：文本识别原文覆盖偶发留用源图、用量趋势悬浮导致布局跳动、马克笔/马赛克笔画空洞、贴图文字标注时十字指针。修复提交 `6bcd6e8`、`434e7d5`、`761e426`、`78da872`，已纳入 19:00 重制的 0.9.3 Setup，待实机确认。此前[0.9.1 四项实机反馈](#091-四项实机反馈)仍无逐项确认。 |
| 最新交付 | [0.9.3 安装包](#最近交付和安装说明)于 2026-12-18 23:00 在 `54b5627`（代码 `ff5f01b`，含本地搜索窗口外观改动）上制包，**34,613,623 字节**，SHA-256 `911a4860d8bec1cf2c05eef549280e29d22f92132954b9c44f2fcf1b98ad7acb`。包含 `ff5f01b` 外观改动与 `d1efd20` 本地搜索面板闪退修复；锁定依赖离线 Release 构建，本次重新编译 `highlighter-native`，其余四个载荷程序由 Cargo 判定为最新沿用，7-Zip 解包核对 16 项载荷哈希一致，第三方声明 294 个 crate、213 份文本，ProductVersion 0.9.3 / FileVersion 0.9.3.0。未签名；FFmpeg/Everything 未内置，更新源与签名证书未落实；未启动、安装、测试或运行 CI。 |
| 当前源码 | 在 `82a8ca9` 对应的 0.9.3 安装包之后，继续修复了录屏并接入[录屏编辑功能](progress.md#recording-editor-alignment)和[设备电量页](progress.md#peripheral-battery)；导航及样式改造和两处编译修复至 `1c3310a`（已随 22:15 Setup）。此后 `d1efd20` 修复[独立本地搜索面板渲染闪退](local-search-crash-handoff.md)，已随 22:36 Setup 入包；`ff5f01b` 按用户 2026-12-18 外观反馈移除本地搜索窗口输入框右侧关闭叉，并将底部排序重设计为字段名加双箭头图标（[本轮记录](progress.md#local-search-appearance)，已随 23:00 Setup 入包）。上述源码已完成离线 Release 编译与载荷校验，未运行测试或实机确认，FFmpeg/Everything 未内置；此后 `0375a9d` 统一搜索窗口排序与录屏工作台 6 个下拉框为「全部来源」同款共用 Picker（[本轮记录](progress.md#dropdown-consistency)，未制包）。 |
| 历史 0.9.3 包 | 17:14 的 `34f715d` 版本（31,768,543 字节、摘要 `dda1db8b220910c324a57f96a628126bf0dd74f523dbf65692f35585b37ceece`）移存 `dist/history/0.9.3-34f715d/`；41fc412 首次交付版本（29,575,751 字节、摘要 `79318405f6240794b6bf0f5e358d20708f58a126ee0c9b254bcf5fb785c13569`）移存 `dist/history/0.9.3-41fc412/`；20:01 的 `51dd551` 版本（31,846,807 字节、摘要 `a5f64d6a3ecb26e7596d62d5177acc090ee6de0aa8da8bb12ec381dea8cf29ae`）移存 `dist/history/0.9.3-51dd551/`；均保留包与同名 `.sha256`；2026-12-18 制包前本机 dist 实际为 19:00 的 `218b0c1` 版本（31,772,243 字节、摘要 `d7a1ab5dd1a8b2611f9846fc6841166bef368d0421873c635642333f0af576be`），已移存 `dist/history/0.9.3-218b0c1/`；2026-12-18 12:46 制包前本机 `dist/` 实际为 08:55 重制的 `183a2c6` 版本（32,134,143 字节、摘要 `bdc03fed…`），已原样移存 `dist/history/0.9.3-183a2c6/`；2026-12-18 22:36 的 `d1efd20` 版本（34,605,885 字节、摘要 `98267902…`）已原样移存 `dist/history/0.9.3-d1efd20/`。 |
| 实机待确认 | 下拉框统一（`0375a9d`，源码未入包）：搜索窗口排序与录屏工作台 6 个下拉框应使用截图历史「全部来源」同款共用 Picker 的触发器与锚定浮层，核对深浅主题、方向箭头高亮、菜单勾选、键盘、点外/Esc 关闭与设置保存；本地搜索窗口外观（`ff5f01b`，已随 23:00 Setup 入包）：输入框右侧关闭叉移除、底部排序只保留字段名加双箭头并高亮当前方向、点击仍可切换八种排序均待实机确认；P2-3 更新源 HTTPS 清单检查、签名安装包验证与证书指纹、断点续传（200/206/416 与中断保留）、校验失败不安装、录制或迁移期间暂缓安装、退出宿主后普通启动安装程序并保留手动选目录、关于页三语布局均待实机确认；发布源与签名证书未落实，当前未签名构建无法安装更新。P2-2 简中/英文/繁体逐页一致性与切换保留输入、OCR 语言、翻译方向，已打开筛选菜单/输入框占位符/子窗标题即时刷新，宿主 AI/用量/截图历史/拆图/剪贴板/设置底层提示与格式化错误在英文/繁体下的显示，原版 ZIP 预览摘要/录屏长说明/自定义功能默认值三语效果均待实机确认。P2-1 数据设置来源分类（Native 目录/`.hnbackup`/原版 ZIP）、普通原版 ZIP 中央目录与 PNG 预览、支持/冲突/跳过原因展示、确认导入生成 Native 历史条目与缩略图、重复导入冲突跳过、失败/取消回滚、原版加密 `.hlbackup.zip` 拒绝提示及原版数据只读不改动均待实机确认；真实原版 ZIP 样本与格式兼容范围待用户提供后核对。P1-8 价格表行内编辑与草稿跨筛选保留、字段级校验与错误高亮/三语提示、改价按生效日期重估显示、来源日志大小/本地数据库大小/时区名/相对扫描时间、全局键盘提示与小时热力图方向键导航、导入 8 MiB 边界与错误本地化、备份「用量统计」模块的创建/预览/恢复（账本与快照替换不合并、不含原始日志）均待实机确认。P1-7 Codex/DSH 真实日志追加时的字节偏移与序号游标、指纹窗口/检查点恢复、截断与替换重建、压缩日志回退、重复刷新不重复计费、累计差值/活跃时间/工具调用跨追加保持及 DSH seed 继承总账与明细一致均待实机确认。P1-6 单据金额/百分比与行内/围栏代码公式判定、混合段落行内公式、公式「复制源码」按钮与三语提示、预览失败复制完整输入、多图来源重编号后选区/行定位一致性、长截图从历史编辑/追加修订/重开与独立副本（含大图合成副本回退）均待实机确认。P1-5 多栏/竖排阅读顺序启发式、长图接缝去重、表格跨行跨列合并与 XLSX mergeCells、Windows OCR 回退及实际 PaddleOCR 识别效果均待确认。P1-4 编辑记录保存/重开、预览裁剪与导出时间一致性、MP4/WebM/GIF 实际编码、编码器能力提示、导出进度/取消/失败清理、不覆盖原片与播放器快捷键限制均待确认；新增鼠标高亮光圈（全屏/窗口/区域帧坐标与 DWM 边框对齐、仅影响下一次录制）、录制完成/恢复后分轨 WAV 保留与删除素材清理、播放器分轨音量/静音、文字标注添加/删除/3 秒时间窗/当前预览/保存重开、空闲片段分析（阈值与跳过裁剪边界）、分轨混音导出与 drawtext 标注叠加（字体/滤镜缺失提示）均待实机确认。P1-3 录制项目索引与跨进程锁、旧 WebM 自动登记与时长/音轨探测、中断/恢复项目关联、移除记录/删除素材/缺失提示、缩略图、内置播放器播放/暂停/拖动定位与快速定位无旧帧、离开页面停止播放均待确认。P1-2 内置 Everything 的已有实例优先、随包资源+许可检测、按需启动自有实例、通信失败不重复启动、宿主退出只关闭自管实例、设置开关启用及外接模式提示均待实机确认；Everything 再分发许可/材料未确认。P1-1 本地搜索的 Shell 图标、文件拖出与目录不误拖、复制文件到剪贴板、Markdown/代码预览排版、AVIF（WIC/系统扩展）解码与失败元数据回退、分页追加保留选择和布局/焦点均待确认；内置 Everything 资源与许可仍未确认。P0-5 安装目录 ffmpeg.exe 优先解析、PATH 回退、libvpx/libvorbis 能力探测及缺 VP8/Vorbis/FFmpeg 的具体提示、关闭声音时缺 Vorbis 仍可无声录制均待确认；FFmpeg 随包资源未确认（缺来源/版本哈希/分发许可与源码提供方式/第三方声明清单），`build.ps1` 与 `collect-notices.ps1` 的可选清单分支尚未打包验证。P0-4 首帧超时、目标丢失、磁盘满、编码器退出、宿主关闭、停止回收线程/进程、主动取消与失败区分、失败素材保留、`recovered.webm` 新文件与恢复不覆盖原素材、临时文件不进最近录制、失败不改上次成功路径均待确认；P0-3 录制全局快捷键的注册、改键/清除/冲突提示、按住不重复切换、游戏模式暂停、托盘/工作台/控制条状态同步、控制条关闭后重开、准备中取消及停止中禁止重启均待确认；P0-2 麦克风与混音的实际采集、权限拒绝/设备断开提示、系统/麦克风四种模式、双路增益与重采样/限幅效果、与视频同步扣除暂停、混音/合并失败回退及最终 WebM 音轨均待确认；P0-1 窗口录制的窗口列表/选择、移动跟随、最小化自动暂停与还原继续、关闭/尺寸变化时保存并提示、捕获受限提示、控制条排除、暂停继续停止、最终 WebM 可播放性及全屏/区域入口回归均待确认。悬浮筛选、窄柱趋势、小时统计、趋势详情与此前四项反馈修复均待用户安装确认。Winc 缺少可确认的 Windows 选区发布接口，不能记为已修复。此前[0.8.0 五项反馈](#080-新增五项实机反馈)及[结果窗样式](#080-实机反馈与划词结果窗调整)仍无逐项确认。区域录制已做首轮实机验证（2026-12-17 23:43–23:58：主屏 900×540、默认 24fps 与系统声音，约 101s；暂停/继续/停止、计时与 WebM 成片通过，详见 progress）；标注确认、0 秒、重复启动、准备期停止恢复、断屏、副屏与托盘/控制条按钮仍未逐项验证。 |

<a id="p2-3-update-license-delivery"></a>

## P2-3 更新渠道、签名与许可（2026-12-18，源码已接入，未入包）

按[开发清单](development-roadmap.md)完成 P2-3，版本号仍为 0.9.3。**未启动应用、未联网检查更新、未下载或运行安装包，未打包或推送；未运行 UI/全仓测试、CI、自动化，只做离线编译、定向宿主单测与许可收集脚本校验。发布源和签名证书/私钥未落实，仓库不包含任何更新地址或密钥。**

- `b276cc9`　[更新模块](../apps/host/src/update.rs)：更新源保存在当前用户偏好 `UpdateSource`（随设置快照/备份/重置），校验 HTTPS、无凭据/查询/片段，长度 ≤ 2048；清单 JSON schema 1 必须有 `version`（数字点分三段）、HTTPS `url`、`sha256`、`size`（1..512 MiB）、`signer`（64 位十六进制证书 SHA-256 指纹），可选 `notes`（≤4000 字符），拒绝未知字段；当前版本 `0.9.3` 按数字比较，仅清单版本更高时提示可更新。
- `b276cc9`　**检查、续传与校验**：WinHTTP GET 拒绝重定向/Cookie/认证，设置超时，清单上限 64 KiB；安装包下载到 `<数据目录>/updates/Highlighter-Native-Setup-<version>-x64.exe`，先写 `.part`，已有部分文件时带 `Range: bytes=<len>-` 续传；服务器返回 200 时从头重写，返回 416 时删除重来；网络中断保留 `.part` 供下次继续；完整后校验大小、SHA-256、`WinVerifyTrustEx`（`WTD_REVOKE_NONE`/`WTD_CACHE_ONLY_URL_RETRIEVAL`/无 UI）与叶证书 SHA-256 指纹；任一失败删除 `.part` 并返回错误，不产生可安装文件；已存在且校验通过的最终文件直接复用。
- `b276cc9`　[关于页更新界面](../apps/ui/src/home/about.rs)与[三语表](../crates/platform-win/src/locale/update.rs)：新增「软件更新」区，更新源输入、保存并检查、发现新版本/已是最新版本、说明、下载校验（中断后可再次点击续传）、已下载状态与「安装更新」；未配置更新源时明确提示发布源与签名证书尚未落实且不会联网；所有新提示提供简中/英文/繁体。网络与哈希/签名操作在后台执行，不影响启动与截图路径。
- `b276cc9`　**安装交接与安全暂缓**：[宿主](../apps/host/src/lib.rs)通过私有管道接收带完整清单的安装请求并再次校验文件；若录制进行中、数据迁移/备份未完成或已有数据/安装请求则仅提示暂缓、不退出；否则确认后优雅关闭子窗与工具、停止资源、释放单实例互斥锁，再通过 `ShellExecuteW("open")` 以普通方式启动安装程序（不传 `/S` 或自定义目录参数，保留手动选目录，不强制重启）；启动失败弹窗提示手动运行。录制/迁移安全检查同时在 UI 与宿主执行。
- `b276cc9`　**许可核对**：`geo-types 0.7.19` 的独立 `LICENSE-APACHE`/`LICENSE-MIT` 取自锁定提交 `981be9feea12cdede572fb252064536cb8b287b1`；`seahash 4.1.0` 的 `LICENSE` 取自其锁定提交 `94b632aeac099031c373599313d5b5f0acbbaec0` 的直接后继提交 `3088c5c912b70b586d27bf553fbe964e025a2c89`（上游补 MIT 文本提交，文本 SHA-256 `23f18e03…`）。三份文件纳入 `tools/setup/licenses/` 并在 `sources.json` 记录校验值；用 `collect-notices.ps1` 在 `.tmp-p23/notices` 试收集：**284 个 crate、211 份去重文本、0 项缺失**（此前 210 份文本且两包缺失）。
- `b276cc9`　**离线单测**：清单字段与 HTTPS/哈希/指纹/大小校验、拒绝非法 JSON 与未知字段；数字版本比较；更新源拒绝 HTTP/凭据/查询/片段；安装包路径与 `.part` 命名；未签名可执行文件无法通过签名校验。

**有限检查**　`cargo check -p platform-win --offline`、`cargo check -p highlighter-host --lib --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有 30 条未使用代码警告）；`cargo test -p highlighter-host --lib update:: --offline`：**4 passed / 0 failed**；`cargo test -p highlighter-host --lib settings::data --offline`：**4 passed / 0 failed**；`pwsh -NoProfile -File tools/setup/collect-notices.ps1 -OutputDirectory .tmp-p23/notices` 输出 284 crates / 211 texts 且无缺失告警。未运行 UI 单测、网络更新检查、实际下载/续传、签名安装包或安装程序。

**未完成 / 待确认**　发布源地址与代码签名证书/私钥尚未落实，当前未签名构建无法通过 `signer` 指纹校验；真实签名安装包的 Authenticode 验证与证书指纹提取、HTTPS 下载/重定向拒绝、断点续传与服务器 200/206/416 分支、下载中断后重试、哈希/签名失败不安装、安装时退出宿主并释放互斥锁、普通启动安装程序与手动选目录、录制或迁移/备份期间暂缓安装及关于页三语布局均待实机确认。`seahash` 许可文本来自锁定提交的下一提交，`sources.json` 仍按锁定提交匹配；未重新打包验证 `THIRD-PARTY-NOTICES.txt` 中两包条目。**P0–P2 清单项已完成；P1-4 剩余缺口见上。**

<a id="p1-4-extras-delivery"></a>

## P1-4 剩余缺口：标注、鼠标高亮、空闲建议与分轨音频（2026-12-18，源码已接入，未入包）

按[开发清单](development-roadmap.md)回补 P1-4 的标注、鼠标效果、空闲片段建议与分轨音频编辑，版本号仍为 0.9.3。**未启动应用、未实机录制/播放/标注/空闲分析/导出，未打包或推送；未运行 UI/全仓测试、CI、自动化，只做离线编译、宿主定向单测与合成素材的本机 FFmpeg 滤镜语法校验。**

- `82a8ca9`　[录制设置与引擎](../apps/host/src/settings/recording.rs)、[recording.rs](../apps/host/src/recording.rs)：新增 `RecordingSettings.cursor_highlight`（serde 默认 `false`，旧设置兼容），录制参数新增「鼠标高亮」开关（录制中修改只影响下一次）；`CursorSpace` 按显示器 `MONITORINFO`、窗口 `DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)`（回退 `GetWindowRect`）或区域选区在显示器内的偏移换算光标帧坐标，环形暗区外不越界；每帧写入 FFmpeg 前在 BGRA 缓冲叠加黄色圆环、中心点与淡光晕，不影响原有 WGC/WASAPI 与会话清理逻辑。
- `82a8ca9`　**分轨保留**：[recording/projects.rs](../apps/host/src/recording/projects.rs) 与 [recording.rs](../apps/host/src/recording.rs) 在正常完成（`finalized_with_audio`）与恢复 `recover_session` 时把实际使用的系统/麦克风分轨 WAV 复制到 `<数据目录>/RecordingTracks/<项目键>/{system,mic}.wav`（键按旧 `legacy_id` 去前缀，路径大小写归一），项目写入 `system_track`/`microphone_track`；`delete_project_media` 清理两根目录内分轨与空目录；旧项目或缺失分轨时不显示分轨控制，导出回退整体静音/音量。
- `82a8ca9`　**编辑记录与播放器**：[EditData](../apps/host/src/recording/projects.rs) 新增 `system_mute`/`system_volume_percent`/`microphone_mute`/`microphone_volume_percent`（默认 100）与 `annotations`（serde 默认空，旧记录兼容），`save_project_edit_plan` 改为接收 `ExportAudio` 与 `Vec<TextAnnotation>`，校验 25–200% 音量、标注 ≤20 条/每条 ≤200 字符/起止有效/无控制字符（换行/制表符除外）。[播放器](../apps/ui/src/home/recording.rs)打开项目时恢复计划字段与分轨路径：有分轨时显示「系统音轨」「麦克风音轨」各自的静音与 50/100/150/200% 循环，无分轨时保留整体静音/音量；新增「标注文字」输入框与「添加标注」（取当前位置，时间窗 3 秒、上限 20 条、空文本/超长提示），列表显示时间段与文字并可「删除标注」，播放位置处于标注区间时在画面下方显示当前文字预览。
- `82a8ca9`　**空闲片段建议**：`suggest_idle_segments(target, min_ms)` 先检查 FFmpeg `freezedetect` 滤镜，执行 `ffmpeg -hide_banner -nostats -loglevel info -i <file> -map 0:v:0 -an -vf freezedetect=n=0.005:d=<min_secs> -f null -`，解析 `lavfi.freezedetect.freeze_start/freeze_end` 日志（未闭合片段以探测时长为终点并按最小时长过滤）；播放器「分析空闲片段」后台执行（≥2 秒），忙碌/无结果/滤镜缺失/失败提示三语显示；每条建议显示时间段与时长，并提供「设为裁剪起点（跳过空闲）」「设为裁剪终点（跳过空闲）」，写入前校验裁剪起止仍有效。
- `82a8ca9`　**导出扩展**：`export_project` 改为接收 `ExportAudio` 与标注切片；校验标注与 0–200% 音量，分轨路径非空时校验文件存在（缺失返回「音频分轨文件已缺失」）。有分轨时按未静音且未整体静音的轨道生成 `-filter_complex`：各轨 `aresample=48000,aformat=fltp stereo,volume`，单轨 `alimiter` 或两轨 `amix(inputs=2,duration=longest,normalize=0)`+`alimiter`，`-map [aout]`；分轨全静音或整体静音时 `-an`；无分轨时沿用原整体音量/静音。标注按裁剪范围裁剪起止（相对秒）生成 `drawtext`（`expansion=none`、字号 `h/18`、白字黑边、底部居中，`enable='between(t,..)'`），文字对 `\`、`'`、`:`、`,`、`;`、`[`、`]`、`=` 做双层转义、换行/制表符转空格，字体依次查找系统 `msyh.ttc`/`msyhbd.ttc`/`simhei.ttf`/`arial.ttf`；有混音时把 `[0:v:0]...[vout]` 拼入同一 `filter_complex` 并 `-map [vout]`，无混音用 `-vf`；GIF 把标注拼到 fps/scale/palette 前；导出前用 `-filters` 检查 `drawtext`（缺失返回「FFmpeg 缺少文字标注滤镜（drawtext）」），缺字体返回「缺少可用字体，无法导出文字标注」。
- `82a8ca9`　**界面与三语**：[录屏工作台](../apps/ui/src/home/recording.rs)新增录制参数「鼠标高亮」开关、播放器分轨/标注/空闲片段控件与说明文案；同步 [home.rs](../apps/ui/src/home.rs) Ctrl+K 关键词/定位、[三语表](../crates/platform-win/src/locale/recording.rs) 24 条三语新文案（含录屏工作台更新后的长说明），`scan_tr` 扫描仅余原有品牌名「Highlighter Native」未列入词典。
- `82a8ca9`　**离线单测**：[recording.rs](../apps/host/src/recording.rs) 新增鼠标高亮像素/边缘裁剪测试；[projects.rs](../apps/host/src/recording/projects.rs) 新增标注转义与裁剪时间、音频混音滤镜/音量、`freezedetect` 闭合/未闭合解析及滤镜名解析测试。

**有限检查**　`cargo check -p platform-win --offline`、`cargo check -p highlighter-host --lib --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有 30 条未使用代码警告）；`cargo test -p highlighter-host --lib recording:: --offline`：**11 passed / 0 failed**（含新增 4 项）；另用本机 FFmpeg 8.1.1 对合成素材验证 drawtext 文本转义、双音轨 `filter_complex` 混音+标注、WebM 单轨混音、GIF 标注链与 `freezedetect` 命令均成功输出。未运行 UI 单测、实际录制/播放/导出、真实字体/滤镜缺失或应用启动。

**未完成 / 待确认**　鼠标高亮在 WGC 画面与窗口 DWM 扩展边框、多屏/混合 DPI、区域选区与窗口移动时的对位和渲染效果，分轨 WAV 体积与长录复制耗时、真实分轨播放/导出音质与混音、标注在视频中的位置/字号/长文本换行（导出按单行显示，换行符仅替换为空格）及预览一致性、空闲检测阈值/性能/跳过空闲的裁剪边界、旧项目兼容与 `RecordingTracks` 清理均待实机确认。**P0–P2 清单项源码均已接入；等待用户实机反馈与外部资源确认（FFmpeg/Everything 分发资源、更新发布源与签名证书）。**

<a id="p2-2-i18n-delivery"></a>

## P2-2 多语言收尾（2026-12-18，源码已接入，未入包）

按[开发清单](development-roadmap.md)从 P2-2 收敛简体、英文与繁体界面和底层提示，版本号仍为 0.9.3。**未启动应用、未实机切换语言或操作各页面，未打包或推送；未运行 UI/全仓测试、CI、自动化，只做离线编译。**

- `30abf27`　[语言表](../crates/platform-win/src/locale.rs)与各分表：补全宿主 AI 验证、HTTP/网络、OCR 翻译、流式生成、设置存储、用量扫描/价格、截图历史/目录/修订、拆图与图像处理、剪贴板收录/解释、外观/输出/水印/遮罩/偏好、录制项目等 170 条底层错误与状态提示，并补「路径」「搜索本地文件」「可选」及录屏工作台当前说明文案；新增 `tr_error` 将带 HTTP 状态码、错误码、Codex 会话路径、自定义功能名的格式化消息按当前语言重建，接入相关界面显示路径。
- `30abf27`　[录屏工作台](../apps/ui/src/home/recording.rs)、[本地搜索设置](../apps/ui/src/home/local_search.rs)、[用量页](../apps/ui/src/home/usage.rs)：状态消息改存稳定键并在渲染时翻译；修复用量自定义区间/导入/加载/清除错误在简体模式显示 `config.usage.*` 原始键的问题，来源 `last_error` 经 `tr_error` 显示；回答、提示词、模型页面与录制播放器错误改用 `tr_error`；原版 ZIP 预览摘要改用三语格式并按当前语言连接名单；自定义功能默认名称与提示词按当前语言生成。
- `30abf27`　[窗口帧](../apps/ui/src/window_frame.rs)与[宿主](../apps/host/src/lib.rs)：收到 `locale::CHANGED` 后无条件重载语言并刷新，窗口更新子窗标题、调用 `refresh_windows`（强制重渲染子视图、已打开筛选菜单与输入框占位符）并通知重绘；宿主同步刷新托盘提示、画布、长截图、水印与贴图角标。本地搜索默认分类名仅在未编辑时随语言更新，已编辑输入与草稿保留；OCR 语言与翻译方向沿用既有设置，不随语言切换改动。

**有限检查**　`cargo check -p platform-win --offline`、`cargo check -p highlighter-host --lib --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有 30 条未使用代码警告）。未运行 UI/全仓测试、语言切换实机操作或应用启动。

**未完成 / 待确认**　简中/英文/繁体逐页一致性与切换保留输入、OCR 语言、翻译方向；切换后已打开筛选菜单、输入框占位符与子窗标题；宿主底层提示在英文/繁体下的显示（AI 连接/HTTP 状态码/Codex 会话、用量来源、截图历史目录/修订、拆图、剪贴板收录/解释、设置保存等）；原版 ZIP 预览摘要、长录屏说明与自定义功能默认值三语效果均待实机确认。诊断包 README、录屏文件名模板与工程编辑记录备注属于存储数据，仍保留中文。**下一项 P2-3 更新渠道、签名与许可。**

<a id="p2-1-legacy-backup-delivery"></a>

## P2-1 原版数据迁移与备份兼容（2026-12-18，源码已接入，未入包）

按[开发清单](development-roadmap.md)从 P2-1 继续补齐数据设置中的来源区分与原版备份 ZIP 只读导入，版本号仍为 0.9.3。**未启动应用、未读取真实原版备份或原版目录，未打包或推送；未运行 UI/全仓测试/CI，只做离线编译与宿主定向单测。** 本机无原版工作区源码/真实备份样本，原版 ZIP 内设置、数据库、工程等结构无法核对，因此仅对普通 ZIP 中的 PNG 截图做自动导入，其余明确列为跳过项。

- `0bd13b4`　[原版备份兼容模块](../apps/host/src/settings/data/backup/legacy.rs)：`classify` 区分 `NativeDirectory`（含 `Highlighter-Native.backup`）、`NativeArchive`（`.hnbackup`）与 `LegacyZip`（`.zip`，含 `.hlbackup.zip`），`.hnbackup` 不进入 ZIP 解析而由现有 `archive::load` 走 Windows 账户 DPAPI/密码校验，保持账户绑定。自实现只读 ZIP32 解析（EOCD/中央目录/本地头、存储与 Deflate 解压、CRC 校验、UTF-8 文件名、路径越界/绝对路径/冒号/控制字符拒绝），限制文件 1 GiB、中央目录 16 MiB、5000 条目、单条目 140 MiB；ZIP64/多卷/未知压缩方式跳过或拒绝。
- `0bd13b4`　**只读预览**：`preview` 返回支持项（合法 PNG，校验 IHDR 尺寸与 3355 万像素上限）、冲突项（按确定性目标名检查当前截图历史目录及 `.thumb/.tags/.ocr` 附属文件）、跳过项及原因（目录、加密条目、非 PNG 未映射、PNG 无效/超限、路径不安全、ZIP64/压缩方式不支持、条目过大、读取失败）与示例名称；不创建目标目录、不解压到磁盘、不修改原版 ZIP。`.hlbackup.zip` 无法作为普通 ZIP 解析时返回明确的加密备份未支持提示并声明原数据未改动。
- `0bd13b4`　**确认导入与回退**：`import` 重新校验来源与冲突，把支持项 PNG 完整读取并校验 CRC、尺寸与 png 解码，生成 Native 历史命名（`<prefix><20位确定性时间戳>-<14位DOS时间>-region-<w>-<h>.png`）与 280×160 内 RGBA 缩略图（透明合成到白底），通过临时文件 + `MoveFileW` 不覆盖写入当前截图历史目录（默认 `Captures-v1` 或已选自定义历史目录）；重复导入同 ZIP 会命中冲突跳过；任一写入/解码失败或取消时删除本次新建的 PNG/缩略图文件。当前无原版目录直接迁移（仅 ZIP）与设置/剪贴板/用量/录屏工程转换，均以跳过项呈现。
- `0bd13b4`　[数据设置备份界面](../apps/ui/src/home/system/backups.rs)与[三语文案](../crates/platform-win/src/locale/backups.rs)：文件选择器提示区分 `.hnbackup` 与原版备份 ZIP，选择后按分类走原账户绑定流程或原版 ZIP 预览；预览卡片显示支持/冲突/跳过计数、支持字节数、示例名称与跳过原因，提供「导入截图」确认（说明只读、不修改原版、失败回滚）与取消；导入结果与错误提示本地化；预览/导入期间沿用取消令牌与关闭窗口保护。
- `0bd13b4`　**离线单测**：来源分类（Native 目录/`.hnbackup`/`.zip`）；合成普通 ZIP 含存储/Deflate PNG、非 PNG、目录、`../` 路径、加密条目、损坏 PNG 的预览计数与原因；导入生成合法 Native 命名与缩略图、重复导入冲突跳过、取消不留文件；非 ZIP 与 `.hlbackup.zip` 加密拒绝。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有 30 条未使用代码警告）；`cargo test -p highlighter-host --lib settings::data::backup --offline`：**4 passed / 0 failed**（含 3 项原版 ZIP 测试）。未运行 UI 单测、真实原版备份导入或应用启动。

**未完成 / 待确认**　原版真实备份 ZIP 结构、加密 `.hlbackup.zip` 的 scrypt/AES-GCM 解密兼容、原版设置/剪贴板/用量/录屏工程迁移、原版数据目录直接导入、ZIP 编码/压缩边界、冲突判定与截图历史扫描/缩略图显示、回滚清理及三语预览文案均待实机或原版样本核对；当前只支持普通 ZIP 的 PNG 截图导入，其余内容明确跳过且不修改原版数据。**下一项 P2-2 多语言收尾。**

<a id="p1-8-usage-page-backup-delivery"></a>

## P1-8 用量页面与备份（2026-12-18，源码已接入，未入包）

按[开发清单](development-roadmap.md)从 P1-8 继续补齐用量页面的价格行内编辑、来源与时区信息、键盘提示、导入边界和可选备份范围，版本号仍为 0.9.3。**未启动应用、未实机编辑价格/备份恢复/导入导出，未打包或推送；未运行 UI/全仓测试/CI，只做离线编译与宿主定向单测。**

- `31f7df2`　[价格行内编辑与校验](../apps/ui/src/home/usage/view.rs)、[页面状态](../apps/ui/src/home/usage.rs)：点击单价行单元格或「编辑」在该行就地展开输入框，新增版本也在表内编辑；保留草稿并在筛选/周期切换重载时按原模型+生效日期恢复编辑目标；逐字段校验模型名、生效日期格式与单价范围，重复或超过 100 条时高亮模型/日期或显示对应提示并聚焦首个错误字段；输入变动清除错误；保存后写回并重新查询重估。`price.rs` 单测验证同一模型不同生效日按日计价、缺失生效日前不计价，以及部分/非法/重复/超限行拒绝。
- `31f7df2`　[来源与时区信息](../apps/ui/src/home/usage/view.rs)、[状态字段](../apps/host/src/usage/types.rs)、[扫描](../apps/host/src/usage/scan.rs)、[存储](../apps/host/src/usage/store.rs)、[时间](../apps/host/src/usage/time.rs)：`SourceStatus` 记录发现日志总字节数并在覆盖状态显示来源日志大小；`Store::data_size_bytes` 汇总 Native 用量账本、回退副本与导入快照大小并显示「数据库」；`time::local_time_zone_label` 通过 Windows 时区 API 返回当前时区名与 UTC 偏移并在覆盖状态显示；上次扫描同时显示本地时间与相对时间。
- `31f7df2`　**键盘提示与热力图**：工具栏下新增键盘操作提示（Tab/Enter/Esc、趋势图与热力图方向键、筛选菜单上下键）；小时热力图增加焦点与方向键/Home/End 移动及选中格高亮，并显示「周一至周日、0 至 23 时；用方向键移动」提示。保留趋势图左右键、Enter 详情及弹窗 Esc 行为。
- `31f7df2`　**导入导出边界**：导入文件预检上限按 8 MiB UTF-16 文本上限的 UTF-8 最坏情况（3 倍字节）拒绝，报告解析/区间/行数/身份/重叠/上限等错误经三语表本地化；`MAX_REPORT_BYTES`、8 MiB、4000 行、800 天、240 份快照、同快照幂等与异快照重叠拒绝保持宿主校验；改价按生效日重估与重复导入不累计沿用既有测试与查询路径。
- `31f7df2`　**可选备份模块**：`Module` 新增 `Usage`（「用量统计」），[备份白名单](../apps/host/src/settings/data.rs)仅允许 `usage.json`、`usage.json.bak`、`snapshots.json`，不读取或复制任何原始 CLI 会话日志；目录/单文件备份、预览、待完成备份清理与 UI 模块勾选同步支持（默认勾选）。恢复时只把备份中的用量文件写入新数据目录并替换当前账本/快照，不与当前账本或已导入快照合并；未选择用量模块的迁移/恢复仍按白名单保留当前用量文件。预览与恢复确认文案明确账本+快照范围与排除原始日志。
- `31f7df2`　**离线单测**：新增价格生效日重估、价格行校验拒绝、备份白名单仅允许账本/快照并拒绝原始日志与临时文件测试。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用代码警告，现 30 条）；`cargo test -p highlighter-host --lib usage:: --offline`：**25 passed / 0 failed**；`cargo test -p highlighter-host --lib settings::data::backup --offline`：**1 passed / 0 failed**。未运行 UI 单测、实机备份创建/恢复、价格编辑或导入导出。

**未完成 / 待确认**　行内编辑布局/焦点/草稿保留、字段错误与三语提示、按生效日重估显示、来源大小/时区/数据库大小、键盘提示与小时热力图导航、导入错误本地化、备份用量模块的目录/单文件创建与恢复替换、未选择时迁移保留均待实机确认；备份恢复仍按整文件替换，不做账本或快照合并。**下一项 P2-1 原版数据迁移与备份兼容。**

<a id="p1-7-usage-incremental-delivery"></a>

## P1-7 用量增量与统计口径（2026-12-18，源码已接入，未入包）

按[开发清单](development-roadmap.md)从 P1-7 继续补齐用量日志增量读取与继承记录口径，版本号仍为 0.9.3。**仅用合成数据做离线编译与宿主定向单测，未读取真实 CLI 日志，未运行全仓测试/CI/自动化，未启动应用或实机用量页，未打包或推送。**

- `4096e08`　[缓存游标](../apps/host/src/usage/store.rs)：`CachedFile` 新增 `cursor: Option<FileCursor>`，持久化已消费字节偏移 `offset`、前缀首/中/尾各最多 4 KiB 的 FNV-128 指纹（`head/mid/tail`）与来源专用 JSON 检查点 `state`。旧 `usage.json` 无游标时自动整文件解析并建立游标。
- `4096e08`　[扫描调度](../apps/host/src/usage/scan.rs)：文件 stamp 变化且属于 Codex/DSH 纯文本日志时，先校验旧前缀三处指纹；匹配则仅读取 `offset` 之后的新增字节与指纹窗口并调用增量续读，成功后替换该文件贡献并更新游标；截断（新长度不大于旧偏移）、替换（指纹不符）、追加尾未以换行结束、检查点反序列化失败、压缩文件或超限时回退整文件重建。新增 `ScanReport.incremental` 与 `bytes_read` 便于核对增量路径。重复刷新仍命中 stamp 缓存，不重读也不重复计费。
- `4096e08`　[Codex 检查点](../apps/host/src/usage/codex.rs)：纯 JSONL 在换行结束时保存 `BucketScanner` 状态（模型/服务档位、累计差值基线、压缩记录状态与去重集合、fork 重放状态）与 `DetailScanner` 完整累加器（上下文、累计 token、fork 截止、会话/项目/模型桶与事件时间、工具/技能调用、去重集合、行号），续读仅处理新增行并得到与整文件一致的桶、活跃时间与明细；压缩 `.zst/.zstd` 日志仍整文件解压重建。
- `4096e08`　[DSH 检查点与序号游标](../apps/host/src/usage/dsh.rs)：纯 JSONL 保存上下文、请求模型、继承计数、`waiting_for_seed`、已完成行号、最大 `seq` 与 `Builder` 累加器（桶、会话、活跃事件、工具/技能去重、标题）；增量续读跳过 `seq <= 上次最大 seq` 的重复/回放行，seed 等待状态跨追加保持；zstd 多帧日志仍整文件解码重建。
- `4096e08`　**继承记录口径核对**：DSH 头部 `version >= 2 && isSeeded=true` 后的 seed 区段（直到 `session/end-seed` 且 `inherited=true`）、`data.inherited=true` 事件及 `seq` 低于头部 `seedLength`/`inheritedEventCount` 的记录，在桶层与明细层统一排除；总账 Token 与项目/会话/工具明细只统计 seed 之后的新增事件，避免分叉子会话重复计费；父会话自身日志仍按其文件单独计入。Codex 分叉 rollout 继续在桶层跳过突发重放前缀（间隔 <500 ms）与跨日 `current_date < rollout_date` 的 token，明细层仅统计 `session_meta` 分叉时间戳之后的事件。合成夹具 `isSeeded=false` 金标不受影响。
- `4096e08`　**离线单测**：新增 Codex 追加只读新增字节（`bytes_read < 全文长度`、`incremental=1`）、活跃时间 30 s 与工具调用跨追加保持、重复尾行不重复计费、截断重建、更大替换内容重建；DSH 追加增量、重复 `seq` 跳过、60 s 活跃时间跨追加、截断重建；DSH seed 等待状态跨追加、`inherited`/低序号排除后总账与明细均等于 seed 后 25 Token，工具明细仅保留 seed 后 `read`。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有 32 条未使用代码警告）；`cargo test -p highlighter-host --lib usage:: --offline`：**23 passed / 0 failed**（新增 3 项扫描测试）。未运行 UI 单测、真实日志扫描、应用启动或打包。

**未完成 / 待确认**　真实 Codex/DSH 日志追加的游标续读、前缀指纹误判边界、压缩日志回退、超大日志的 `usage.json` 检查点体积与 64 MiB 存储上限、跨追加累计差值/活跃时间/去重与 seed 继承在真实日志中的表现均待实机确认；OpenCode SQLite 仍每次按 stamp 整库读取。**下一项 P1-8 用量页面与备份。**

<a id="p1-6-doc-formula-long-edit-delivery"></a>

## P1-6 文档公式与长截图编辑（2026-12-18，源码已接入，未入包）

按[开发清单](development-roadmap.md)从 P1-6 继续，版本号仍为 0.9.3。**未启动应用、未实机编辑/导出或操作长截图历史，未打包或推送；未运行 UI/全仓测试/CI，只做离线编译与宿主定向单测。**

- `3220837`　[文档 Markdown 公式判定](../apps/host/src/ai/vision/layout/markdown.rs)：单美元包裹的纯金额/数字（如 `$12$`、`$3.14$`）不再被识别为公式；`looks_like_math` 的短字母/数字形式要求至少 1 个且至多 2 个字母，因此 `$x$`、`$x_1$`、含运算符或 LaTeX 命令的表达式仍为公式；行内代码与围栏代码样例保持原文。新增离线单测覆盖金额/百分比/货币、代码样例、混合段落行内公式及复杂表达式。
- `3220837`　[公式界面](../apps/ui/src/document/formula.rs)与[三语文案](../crates/platform-win/src/locale/panels.rs)：源码操作新增「复制源码」，始终复制编辑框完整原文（保留 `$…$`/`$$…$$` 定界符），成功提示「已复制公式源码」；预览失败（语法/不支持/超限）时仍可通过该按钮复制完整输入。保留「复制 LaTeX」「复制线性文本」及其线性转换失败回退。
- `3220837`　[文档定位与多图来源](../apps/ui/src/document/local.rs)、[来源重映射](../apps/ui/src/document/sources.rs)：本机识字行框在写入 `Mapping` 前裁剪到已确认选区矩形，使点选/高亮定位与结果块范围保持一致；`keep_confirmed_sources` 改为按源图在数组中的真实索引重映射（保留原 `number` 供展示），避免依赖 `number - 1` 的潜在错位。文本编辑后仍由 `Row::positions` 比对原文停止套用旧行位置。
- `3220837`　[历史编辑](../apps/host/src/surface/gallery/revision.rs)与[截图历史页](../apps/ui/src/home/shots/view.rs)：移除 `Source::Long` 的编辑限制，长截图卡片的「编辑」按钮可见并按原版本/修订机制打开编辑器；保存写新版本、重开还原标注、另存独立副本、原 V1 保留与超 8M 像素大图另存为合成副本的既有回退保持一致。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有 32 条未使用代码警告）；`cargo test -p highlighter-host --lib ai::vision::layout::markdown --offline`：**2 passed / 0 failed**。未运行 UI 单测（既有 `Stop` 枚举历史编译阻塞）、实机长截图编辑/重开/副本保存或应用启动。

**未完成 / 待确认**　金额/代码判定、混合段落与复杂公式显示、预览失败复制源码、多图来源编号与行定位、长截图从历史编辑/保存修订/重开/独立副本及大图限制均待实机确认；复杂公式的完整 TeX 语法仍不在本地渲染范围（保留源码可复制），多图行定位仍依赖识别后端返回的行框。**下一项 P1-7 用量增量与统计口径。**

<a id="p1-5-ocr-table-delivery"></a>

## P1-5 OCR、长图和表格（2026-12-18，源码已接入，未入包）

按[开发清单](development-roadmap.md)从 P1-5 继续，版本号仍为 0.9.3。**未启动应用、未实机 OCR/Excel，未打包或推送；未运行 UI/全仓测试/CI，只做离线编译与定向单测。**

- `299e9cb`　[阅读顺序](../apps/host/src/local_ocr/order.rs)：`finalize` 仅处理有 `bounds` 的行：先按矩形重叠（≥50%）与文本相等/包含（≥80%）合并长图重叠区重复行并保留较长文本；若高窄行占比过半（≥3 行）按竖排从右到左列、列内自上而下排序；否则以页宽 60% 识别通栏行切分区段，区段内按水平重叠（≥25% 最小宽）聚为栏，仅当栏间垂直范围重叠（≥1/3 最小高）时按栏目从左到右、栏内自上而下排序，单栏保持自上而下；无坐标行附在末尾。`Image::read` 在 Paddle/Windows OCR 回退选择完成后对 `Output::Lines` 调用该归一化，保留 `bounds` 原图映射与取消/限额逻辑。
- `299e9cb`　[表格与 XLSX](../apps/host/src/table.rs)：常规高度单元格先聚行，高单元格按最大纵向重叠（同分取较早行）并入基准行，并按后续行中心是否落入其纵向范围计算 `row_span`；单元格按水平边界跨过列切分计算 `col_span`，合并范围覆盖的重复单元格剔除并排序；[xlsx](../apps/host/src/table/xlsx.rs) 在 `sheetData` 后写入 `<mergeCells count="N"><mergeCell ref="A1:B1"/></mergeCells>`（支持行列跨度）。
- **定向单测**　双栏+通栏标题顺序、竖排右起顺序、重复行去重；普通 2×2、跨两列表头、跨两行单元格及 XLSX `mergeCells` 字符串断言。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用代码警告）；`cargo test -p highlighter-host --lib local_ocr:: --offline`：**2 passed / 0 failed**；`cargo test -p highlighter-host --lib table:: --offline`：**1 passed / 0 failed**。未运行 UI 单测、实机 PaddleOCR/Windows OCR 或 Excel 打开验证。

**未完成 / 待确认**　排序与去重/合并均为基于 OCR 几何框的启发式：真实双栏混排图文、竖排、长图接缝、极近重复行、复杂合并表头与 Excel 打开校验均待实机确认；Windows OCR 回退保留。**下一项 P1-6 文档公式与长截图编辑。**

<a id="p1-4-edit-export-delivery"></a>

## P1-4 时间线、剪辑与导出（2026-12-18，源码部分接入，未入包）

按[开发清单](development-roadmap.md)从 P1-4 继续，版本号仍为 0.9.3。**未启动应用、未实机导出或播放，未打包或推送；未运行 UI/全仓测试/CI，只做离线编译和宿主定向单测。**

- `273e791`　[编辑记录与导出](../apps/host/src/recording/projects.rs)：`ProjectEdit` 增加向后兼容的 `data` 字段；新增 `EditData`、`latest_edit_plan`、`save_project_edit_plan`（校验起止与音量，`trim-audio` 记录以 JSON 保存在项目索引中，不改原片）。`export_project` 校验源文件/范围/格式并按格式核对 FFmpeg 编码器（`libx264`+`aac`、`libvpx`+`libvorbis`、`gif`），缺失返回具体提示；使用 `-ss`/`-t`、静音 `-an` 或 `volume` 滤镜输出到原片旁不重名的 `原名-export.<ext>`；读取 `-progress pipe:1` 更新千分比进度，取消时终止进程并删除半成品，失败/空文件清理并返回错误。
- `273e791`　[录屏工作台](../apps/ui/src/home/recording.rs)与[主窗键盘处理](../apps/ui/src/home/recorder.rs)：播放器新增裁剪范围与进度条高亮、设起点/终点为当前位置、预览裁剪（终点停止）、静音、音量 50/100/150/200% 循环、MP4/WebM/GIF 循环、保存编辑记录（重开自动恢复）、导出/取消、进度与结果提示；播放器快捷键仅空格/左右/Esc 并显示提示，不采集输入内容；补充[三语文案](../crates/platform-win/src/locale/recording.rs)与 Ctrl+K「剪辑与导出」。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用代码警告）；`cargo test -p highlighter-host --lib recording:: --offline`：**7 passed / 0 failed**。未运行 UI 单测、实机 FFmpeg 导出、真实项目保存/重开或应用启动。

**未完成 / 待确认**　编辑记录保存/重开、预览与导出时间一致性、MP4/WebM/GIF 实际编码与缺失编码器提示、进度/取消/失败清理、不覆盖原片及快捷键限制均待实机确认。**尚未接入**：标注、鼠标效果、空闲片段建议及分轨音频编辑（当前仅能调整已混合音频的整体静音/音量）。后续已按清单接入 P1-5 OCR/长图/表格。

<a id="p1-3-projects-delivery"></a>

## P1-3 录制项目历史与回放（2026-12-18，源码已接入，未入包）

按[开发清单](development-roadmap.md)从 P1-3 继续，版本号仍为 0.9.3。**未启动应用、未实机录制/播放，未打包或推送；未运行 UI/全仓测试/CI，只做离线编译和宿主定向单测。**

- `401958f`　[项目索引与媒体工具](../apps/host/src/recording/projects.rs)：在 `settings::data_root()` 保存 `recording-projects.json`（Windows 命名互斥锁、临时文件替换、4 MiB 上限、1000 项目上限）。项目含稳定 ID（时间戳+进程+计数，旧文件按小写路径 FNV 散列）、名称、媒体路径、`source_path` 原素材关联、创建/修改时间、时长、音轨、状态、`edits` 编辑记录与 `removed` 标记；`append_project_edit` 写入编辑记录。录制成功/中断写入项目；失败保留会话时登记 `interrupted` 项目，恢复成功后更新为 `recovered` 并追加恢复编辑项；旧输出目录 WebM 自动登记为 `legacy` 并用 FFmpeg `-i` 输出解析时长与音频流。`list_projects` 实时标记缺失；`remove_project` 只移除记录、`restore_project` 恢复、`delete_project_media` 删除当前媒体并标记移除、`locate_project` 在资源管理器定位（缺失报错）。
- `401958f`　**缩略图与播放会话**：`video_thumbnail` 用 FFmpeg 单帧 PNG 输出；`start_player` 启动 `fps=12,scale<=800` 的 FFmpeg `image2pipe` PNG 流，后台线程按 PNG 块拼帧，`PlayerSession::take_latest/finished/stop` 管理子进程与读取线程（Drop 时停止）；`media_duration_ms` 为旧项目补测时长。
- `401958f`　[录屏工作台](../apps/ui/src/home/recording.rs)与[三语文案](../crates/platform-win/src/locale/recording.rs)：新增「录制项目」区（异步刷新、按需缩略图、状态/时长/音轨/编辑数/缺失与移除标记、原素材路径；播放/定位/移除记录/恢复记录/删除素材二次确认）；保留最近录制默认播放器入口。新增内置播放器区（PNG 帧显示、播放/暂停、±5 秒、进度条点击与拖动定位、时间显示、关闭），每次定位销毁旧会话并清空旧图，拖动节流 120ms；离开页面、开始录制或删除当前项目时停止播放。补充 Ctrl+K「录制项目/内置播放器」定位。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用代码警告）；`cargo test -p highlighter-host --lib recording:: --offline`：**7 passed / 0 failed**（新增媒体探测解析与项目 ID/音轨断言）。未运行 UI 单测、实机 FFmpeg 缩略图/播放、真实项目读写或应用启动。

**未完成 / 待确认**　项目文件跨进程锁与持久化、旧 WebM 登记与时长/音轨解析、失败/恢复项目关联、移除记录与删除素材区别、文件缺失提示、缩略图显示、播放器帧率/同步/暂停/进度条点击拖动、快速拖动不显示旧帧、离开页面停止播放及布局/DPI/三语均待实机确认；时间线剪辑、音轨调整与导出（P1-4）未接入，当前编辑记录仅数据与计数显示。后续已按清单接入 P1-4 剪辑与导出核心。

<a id="p1-2-everything-delivery"></a>

## P1-2 内置 Everything（2026-12-18，源码接入；资源未确认，保持外接模式）

按[开发清单](development-roadmap.md)从 P1-2 继续，版本号仍为 0.9.3。**未提供 Everything 二进制、版本来源与再分发许可材料；未启动应用/真实 Everything，未运行 UI/全仓测试/CI，未打包或推送。**

- `55848e8`　[查询宿主](../apps/host/src/local_search.rs)：`bundled_candidates` 检查程序目录与 `tools` 下 `Everything.exe`/`everything.exe`；`bundled_resource` 还要求同目录存在非空 `Everything-LICENSE.txt` 才视为资源齐备。`Status.bundled_available` 反映真实检查结果。宿主打开搜索面板时调用 `start_bundled_if_allowed`：仅在无任何 Everything IPC 窗口、`SearchSettings.use_bundled_everything` 开启、资源+许可齐备时，以 `-instance HighlighterNative -minimized` 启动自管实例；`attempted/failed` 阻止重复启动（含已有窗口通信失败场景）；只在宿主进程执行（`--local-search-ui` 子进程跳过）。新增 `shutdown()`，宿主退出时只终止并等待本进程创建的 `Child`，不接触外部实例；[宿主退出流程](../apps/host/src/lib.rs)已调用。
- `55848e8`　[设置页](../apps/ui/src/home/local_search.rs)与[搜索面板](../apps/ui/src/local_search.rs)：设置页根据 `bundled_available` 显示随包可用/外接模式说明，缺资源或许可时禁用内置开关；未运行状态区分随包可用与外接模式；面板在随包可用且设置开启时打开后最多轮询 8 秒等待内置实例出现，之后沿用 30 秒就绪轮询；补充[三语文案](../crates/platform-win/src/locale/search.rs)。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用代码警告）；`cargo test -p highlighter-host --lib local_search:: --offline`：**5 passed / 0 failed**；`cargo test -p highlighter-host --lib settings::search:: --offline`：**1 passed / 0 failed**。未运行 UI 单测、实机 Everything 或随包实例启动。

**未完成 / 待确认**　**仍缺资源**：Everything 的再分发许可与许可文本、选定版本/来源、SHA-256 与打包脚本接入及安装目录 `Everything-LICENSE.txt` 均未确认，因此当前仍未随包提供，`bundled_available=false`，明确保持外接模式。按需启动参数、等待就绪、通信失败不重启和退出仅关闭自管实例需在资源齐备后实机确认。后续已按清单接入 P1-3 录制项目历史与回放。

<a id="p1-1-search-delivery"></a>

## P1-1 本地搜索体验（2026-12-18，源码已接入，未入包）

按[开发清单](development-roadmap.md)从 P1-1 继续，版本号仍为 0.9.3。**未启动应用、未连接真实 Everything 或用户文件，未打包或推送；未运行 UI/全仓测试/CI，只做离线编译和宿主定向单测。**

- `7882e0c`　[查询宿主](../apps/host/src/local_search.rs)：`shell_icon` 用 `SHGetFileInfoW` 取图标、`GetIconInfo`/`GetDIBits` 转 RGBA（32bpp 色彩+1bpp 掩码回退）并编码 PNG，按目录/扩展名/自定义图标完整路径缓存 256 项。`preview_file` 对 AVIF 经 Windows Imaging Component（`IWICImagingFactory` 解码、`IWICFormatConverter` 转 `32bppBGRA`）转 PNG，像素上限 16,777,216；失败返回 `image-decode-failed` 元数据。`Preview` 增加 `image_png`；保持文本 512 KiB、图片 24 MiB 限制。
- `7882e0c`　[搜索面板](../apps/ui/src/local_search.rs)与[原生拖放](../apps/ui/src/file_drag.rs)：可见行按需异步请求并缓存图标（`icons`/`icon_tasks`，加载前显示扩展名徽标/文件夹图标）；行左侧按下后移动 ≥4px 且不是文件夹才启动 OLE `DoDragDrop`（`IDataObject`+`IDropSource`，`CF_HDROP`，默认复制效果），拖动后抑制误触单击；目录不启动拖动。新增「复制文件」行内操作（`CF_HDROP` 写剪贴板）及「已复制路径/已复制文件」底部提示；保留打开所在目录、复制路径、打开与分页追加不改变选择。
- `7882e0c`　**预览与文案**：Markdown 解析为标题/段落/列表/引用/分隔线/代码块的原生文本元素，不解析执行 HTML（最多 2000 块、代码块 400 行）；代码按行号显示（最多 4000 行）；AVIF 转码图用 PNG 格式显示，无法解码显示元数据；补充搜索窗口[三语文案](../crates/platform-win/src/locale/search.rs)。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用代码警告）；`cargo test -p highlighter-host --lib local_search:: --offline`：**5 passed / 0 failed**；`cargo test -p highlighter-host --lib settings::search:: --offline`：**1 passed / 0 failed**。未运行 UI 单测（既有 `Stop` 枚举引用阻塞历史）、实机 Everything、真实拖放/剪贴板/AVIF 或应用启动。

**未完成 / 待确认**　Shell 图标实际提取与缓存、拖放阈值/文件夹不拖/其他应用接收、复制文件粘贴到资源管理器、Markdown/代码/AVIF 实际呈现与三语、WIC AVIF 依赖系统图像扩展时的回退、分页追加选择和面板布局/焦点/DPI 均待实机确认。后续已按清单接入 P1-2 内置 Everything 按需启动逻辑（资源未确认，当前仍保持外接模式）。

<a id="ffmpeg-delivery"></a>

## P0-5 FFmpeg 随包分发准备（2026-12-18，源码与脚本已接入，未随包）

按[开发清单](development-roadmap.md)从 P0-5 继续，版本号仍为 0.9.3。**未复制或提交 FFmpeg 二进制，未打包、未启动应用、未运行安装脚本或实机录制，未推送。分发资源未获确认，当前安装包仍不内置编码器。**

- `33e3bef`　[录制引擎](../apps/host/src/recording.rs)：`find_ffmpeg` 按程序目录 `ffmpeg.exe`、`tools/ffmpeg.exe`、PATH `ffmpeg` 依次执行 `-hide_banner -encoders` 并解析 `libvpx`/`libvorbis`。必须找到 `libvpx` 候选，否则 `ERROR_ENCODER_VPX=12`；候选缺少 `libvorbis` 时返回 `Encoder { vorbis: false }`，仅在请求系统声音/麦克风录制时返回 `ERROR_ENCODER_VORBIS=13`（关闭声音可录无声视频）。无可用候选保留 `ERROR_NO_ENCODER=2`。`ERROR_NO_ENCODER` 与两条新错误码提供具体处理提示并补三语文案；`prepare_region`、`run_recording`、`recover` 统一使用新探测。
- `33e3bef`　**可选随包脚本**：`tools/setup/build.ps1` 增加 `-FfmpegManifest`（默认 `tools/setup/ffmpeg-resources.json`）与 `-FfmpegResources`（默认 `.tmp-ffmpeg-resources`）。清单存在时校验 `version`/`license`/`source_url`（https）、`binary` 与 1–8 条 `notices` 的 `source`/`name`/`size`/`sha256`，从资源目录核对大小与 SHA-256 后复制为 `ffmpeg.exe` 与声明文件，生成 `$work/ffmpeg-files.nsh` 的 `ffmpeg_files` 宏并传 `/DHAVE_FFMPEG=1`、`/DFFMPEG_INCLUDE=...`，同时传 `-Ffmpeg` 给 `collect-notices.ps1`。`collect-notices.ps1` 追加 FFmpeg 版本/许可/来源/文件哈希清单。`HighlighterNative.nsi` 支持 `HAVE_FFMPEG` 下的提取/校验/回滚/迁移/卸载与 `FfmpegPayload` 注册标记。清单缺失时保留原载荷与行为，不加入编码器。
- **本地环境核对（参照，未采用）**　本机 PATH 的 `ffmpeg` 为 `8.1.1-full_build-www.gyan.dev`（`--enable-gpl --enable-version3`），227,398,656 字节，SHA-256 `09948d4cdd0650da6ff5a87577469f2a218dc2615ae379f8f734d24c49de0f73`，`-encoders` 含 `libvpx`/`libvorbis`；其 `bin` 目录仅见三个可执行文件，未附可核对的分发许可与源码获取材料，未采用为随包资源。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用代码警告）；`cargo test -p highlighter-host --lib recording:: --offline`：**5 passed / 0 failed**（新增 `parse_ffmpeg_encoders` 与 VPX/Vorbis 错误文案断言）。PowerShell 解析器检查 `build.ps1` 与 `collect-notices.ps1` 语法通过。未运行安装脚本、NSIS/7-Zip、打包、应用或实机录制。

**未完成 / 待确认**　**仍欠缺的分发材料**：选定的 FFmpeg 构建来源与版本、可核验的 SHA-256 清单、GPL/LGPL 对应的许可文本与源码获取/提供材料、第三方组件与构建配置声明；`tools/setup/ffmpeg-resources.json` 与 `.tmp-ffmpeg-resources` 尚未提供。当前源码仅完成安装目录优先解析、PATH 兼容、VP8/Vorbis 能力提示与脚本可选打包接口，**不宣称已随包**。后续取得资源后需验证清单校验、打包载荷、安装目录直接解析、PATH 回退及缺失/能力不足提示。后续已按清单接入 P1-1 本地搜索体验。

<a id="recovery-delivery"></a>

## P0-4 异常收尾与素材恢复（2026-12-18，源码已接入，未入包）

按[开发清单](development-roadmap.md)从 P0-4 继续，版本号仍为 0.9.3。**未启动应用、未实机录制或模拟崩溃/磁盘满/恢复，未打包或推送；未运行全仓测试/CI，只做离线编译与已有录制定向单测。**

- `030b8bd`　[WGC 采帧](../apps/host/src/recording/wgc.rs)：`next_frame` 改为接收停止标志，2 秒帧等待按 50 ms 分片检查并在停止时返回 `Interrupted`，采集线程停止回收不再受 2 秒等待阻塞。
- `030b8bd`　[录制引擎](../apps/host/src/recording.rs)：移除输出目录直接写临时 `.video.webm/.audio.wav` 的做法，改为每个会话在 `.recording/<输出词干>` 下写 `video.part`、`system.audio.wav`、`mic.audio.wav`、`meta.txt`（增益）；`recent_recordings` 过滤隐藏与 `.part/.video.` 等临时名。编码器等待改为 `wait_encoder`（5 秒超时后 `kill`+`wait`），FFmpeg stderr 通过独立线程保留尾部用于识别磁盘满并映射到 `ERROR_DISK=11`。循环结束记录 `user_stop`，区分主动取消（0 帧或倒计时/首帧前停止）、窗口中断（保存已录内容并带错误码）和失败。
- `030b8bd`　**失败素材与恢复**：0 帧失败或主动取消清理会话目录；有帧但采集/编码失败、编码超时或进程异常退出时，把会话目录移入 `.recovery` 保留完整/部分媒体素材，不更新 `RecordingLastOutput`。新增 `recovery_pending`/`recover()` 与宿主命令 `RECORD_RECOVER=67`：仅空闲时扫描 `.recovery` 与 `.recording`，对未标记 `recovered.txt` 的会话尝试音频混音（失败逐轨回退）或 FFmpeg 重新封装为新的不重名 `<原名>-recovered.webm`；崩溃时数据长度为 0 的 WAV 在会话目录复制并修复头部副本，原素材保持不变；成功后写入 `recovered.txt` 标记且保留原素材。
- `030b8bd`　[录屏工作台](../apps/ui/src/home/recording.rs)与三语[文案](../crates/platform-win/src/locale/recording.rs)：空闲且有待恢复素材时显示「中断录制恢复」提示和「恢复中断录制」按钮，恢复后刷新最近录制、待恢复计数与结果提示；补充 `ERROR_DISK`、恢复提示文案与 Ctrl+K 搜索条目。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用代码警告）；`cargo test -p highlighter-host --lib recording:: --offline`：**5 passed / 0 failed**（含临时/恢复文件名与磁盘错误识别断言）。未运行实机录制、FFmpeg/WGC 采集、崩溃或恢复演练、UI/全仓测试、CI、探针、自动化或应用启动。

**未完成 / 待确认**　首帧超时、目标丢失、磁盘满、编码器退出与宿主关闭实机收尾，停止回收采集线程/编码进程，失败素材在 `.recovery` 的保留与工作台恢复按钮，恢复生成新文件且不覆盖原素材，崩溃 WAV 头修复，临时文件不进最近录制及失败不改上次成功路径均待实机确认；恢复目前会保留原素材与恢复标记，不提供清理入口。后续已按清单接入 P0-5 FFmpeg 探测与可选随包脚本。

<a id="shortcut-bar-delivery"></a>

## P0-3 全局快捷键与控制条（2026-12-18，源码已接入，未入包）

按[开发清单](development-roadmap.md)从 P0-3 继续，版本号仍为 0.9.3。**未启动应用、未实机注册热键/录屏，未打包或推送；未运行全仓测试/CI，只做离线编译和已有录制定测。**

- `fb8cfb7`　[命令表与热键](../apps/host/src/home.rs)、[快捷键寄存](../apps/host/src/tools/keys.rs)：`KEY_COMMANDS` 由 24 项扩为 26 项，在末尾追加「开始/停止录制」（`RECORD_TOGGLE=65`）和「暂停/继续录制」（复用 `RECORD_TOGGLE_PAUSE=63`），原有命令值不变；注册 ID 追加 86/87。新命令默认未绑定；设置页改键、清除、保存与冲突提示沿用现有流程。`WM_HOTKEY` 处理新增按键仍按下校验，配合 `MOD_NOREPEAT` 防止按住连续切换；游戏模式仍暂停全部快捷键。
- `fb8cfb7`　[录制引擎](../apps/host/src/recording.rs)：新增 `toggle()`（空闲/失败开始全屏录制，准备/录制/暂停时停止或取消，`PHASE_STOPPING` 忽略）；`Recorder` 内存记录控制条区域，新增 `show_bar()` 按当前区域重开控制条，区域录制保持原选区位置。准备期取消和停止期禁重启逻辑沿用并补充托盘/按钮呈现。
- `fb8cfb7`　[托盘](../apps/host/src/lib.rs)、[录屏工作台](../apps/ui/src/home/recording.rs)与[控制条](../apps/ui/src/recording_bar.rs)：托盘开始项按阶段显示「开始全屏录制 / 取消录制 / 停止录屏 / 正在停止录制…（禁用）」，暂停/继续项保持；活动会话新增「显示录屏控制条」菜单项。工作台状态行新增「显示控制条」，准备阶段按钮改为「取消录制」；控制条准备阶段也显示「取消录制」。快捷功能「其它」与快捷键页加入两项录制命令，补充[三语文案](../crates/platform-win/src/locale/recording.rs)与搜索关键词；`Home::send` 不再把录制命令返回的状态包写入 `states`。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用代码警告）；`cargo test -p highlighter-host --lib recording:: --offline`：**4 passed / 0 failed**。未运行实机热键或 UI 测试、全仓测试、CI、探针、自动化或应用启动。

**未完成 / 待确认**　全局快捷键注册/改键/清除/冲突、按住防连发、游戏模式暂停、托盘/工作台/控制条状态同步、控制条关闭后从工作台或托盘重开、准备阶段取消、停止阶段禁止重复启动均待实机确认。后续已按清单接入 P0-4 异常收尾与素材恢复。

<a id="mic-mix-delivery"></a>

## P0-2 麦克风与混音（2026-12-18，源码已接入，未入包）

按[开发清单](development-roadmap.md)从 P0-2 继续，版本号仍为 0.9.3。**未启动应用、未实机录制或访问麦克风，未打包或推送；未运行全仓测试/CI，只做离线编译检查和针对改动的离线单元测试。**

- `e226d23`　[音频采集](../apps/host/src/recording/audio.rs)：`capture` 同时支持默认渲染端点回环与默认输入端点（麦克风），仍用 WASAPI 共享模式原生混音格式写临时 WAV；每轨错误单独返回。`mux` 通过 FFmpeg `filter_complex` 将保留音轨 `aresample=48000`、`aformat` 为 `fltp/stereo`、按各轨增益 `volume`、两轨 `amix`（`normalize=0`）后用 `alimiter=limit=0.95:level=0` 限幅，再编码 `libvorbis` 并复制视频流。
- `e226d23`　[录制引擎](../apps/host/src/recording.rs)：新增 `ActiveClock` 在视频循环与所有音轨间共享，暂停/恢复统一停表和补静音；按设置决定无声/仅系统声/仅麦克风/混音。音轨结果决定最终音轨掩码：采集失败仅丢弃失败轨，混音失败先尝试逐轨单独 mux，全部失败则回退无声视频；新增 `AUDIO_TRACK_*`/`AUDIO_WARNING_*` 与 `Status.audio_tracks/audio_warning/audio_known`，状态打包保留原 phase/elapsed/error 位并新增音轨信息位；`audio_tracks_key`/`audio_warning_key` 提供三语键。
- `e226d23`　[录制设置](../apps/host/src/settings/recording.rs)与[录屏工作台](../apps/ui/src/home/recording.rs)：`RecordingSettingsV1` 增加 `audio_microphone`（默认 false，旧 JSON 兼容）、`audio_system_gain`/`audio_microphone_gain`（50/75/100/125/150/200%，默认 100），校验与恢复默认沿用；工作台新增麦克风开关、系统音量/麦克风音量下拉，状态区显示实际保留音轨与警告，更新说明和[三语文案](../crates/platform-win/src/locale/recording.rs)；[控制条](../apps/ui/src/recording_bar.rs)适配新状态解包；Ctrl+K 增加麦克风、系统音量、麦克风音量定位与搜索关键词。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用代码警告）。`cargo test -p highlighter-host --lib recording:: --offline`：**4 passed / 0 failed**；`cargo test -p highlighter-host --lib settings::recording:: --offline`：**1 passed / 0 failed**。未运行 FFmpeg/WASAPI 实机采集、UI/全仓测试、CI、探针、自动化或应用启动。

**未完成 / 待确认**　实际麦克风采集与权限/隐私拒绝、系统声音与麦克风混合和重采样/限幅、默认关闭且启用后仅在录制时采集、双路与视频同步扣除暂停、设备断开/混音失败时的回退与实际音轨提示、无声/仅系统声/仅麦克风/混音四种模式、最终 WebM 音轨可播放性均待实机确认。默认输入/输出设备不做设备选择与持久化。后续已按清单接入 P0-3 全局快捷键与控制条。

<a id="window-recording-delivery"></a>

## P0-1 窗口录制（2026-12-18，源码已接入，未入包）

按[开发清单](development-roadmap.md)从 P0-1 继续，版本号仍为 0.9.3。**未启动应用、未实机录制、未打包或推送；未运行单测/测试/CI，只做了离线编译检查。**

- `591fdc5`　[宿主录制引擎](../apps/host/src/recording.rs)与 [WGC 采集](../apps/host/src/recording/wgc.rs)：`windows()` 按 Z 序枚举可见、有标题、未最小化的顶层窗口（最多 48 个；跳过本进程、工具窗、 cloaked 与已有显示亲和性的窗口），`WindowInfo` 只作当次选择不持久化。`start_window` 校验 HWND 的进程/窗口类/可见性/最小化/显示亲和性与矩形，经 `RECORD_START_WINDOW`（`64 | hwnd << 8`）进入宿主；WGC 用 `CreateForWindow` 采集原 HWND，沿用偶数取偶、`CopySubresourceRegion` 和 FFmpeg 编码。倒计时后、首帧前复核目标；录制中每帧检查窗口状态：关闭/隐藏 → 结束并保存，最小化 → 自动暂停并进入 `PHASE_PAUSED` + `ERROR_WINDOW_MINIMIZED`（还原后继续），尺寸变化 → 结束并保存，显示亲和性受限 → 阻止/结束；从不回退到显示器或其他窗口。新增 `ERROR_WINDOW_CLOSED`/`ERROR_WINDOW_MINIMIZED`/`ERROR_WINDOW_RESIZED`/`ERROR_WINDOW_BLOCKED`，`SavedWithError` 会更新最近输出并保留具体提示。
- `93d77d4`　[录屏工作台](../apps/ui/src/home/recording.rs)与三语[录屏文案](../crates/platform-win/src/locale/recording.rs)：工作台可在「录制显示器 / 录制窗口」间切换，窗口列表显示标题、应用与尺寸并支持重新读取；开始按钮按当前模式分派，窗口最小化暂停时显示还原提示，结束但已保存时刷新最近录制。[Ctrl+K 搜索项](../apps/ui/src/home.rs)新增「录制目标」「录制窗口」定位。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用代码警告）。未运行 `cargo test`、全仓测试、CI、探针、自动化、实机采集或应用启动。

**未完成 / 待确认**　窗口录制的 WGC 实际窗口采集、移动跟随、最小化自动暂停/还原继续、关闭/隐藏/尺寸变化时保存与提示、捕获受限提示、控制条排除、暂停继续停止、窗口枚举与 DPI/多屏、最终 WebM 可播放性和全屏/区域入口回归均待实机确认。窗口列表不持久化选择，最多列 48 个可见有标题窗口。后续已按清单接入 P0-2 麦克风与混音。

<a id="region-recording-delivery"></a>

## 截图工具栏区域录制（2026-12-17，源码已接入，已入 0.9.3 包）

按[区域录制专项交接](region-recording-handoff.md)把普通桌面截图选区接到现有全屏录屏引擎，版本号仍为 0.9.3。**2026-12-17 23:43–23:58 已用新装 0.9.3 包做首轮实机验证（主屏 900×540、默认设置、约 101s）：VP8 900×540 + Vorbis、暂停/继续计时、停止清理与最近保存通过，详见 [progress.md](progress.md)；未覆盖项仍待确认。**

- `b1a7f03`　[WGC 采集](../apps/host/src/recording/wgc.rs)新增物理源矩形裁剪：`D3D11_BOX` 用显示器局部坐标，`CopySubresourceRegion` 到输出大小的 staging 纹理，逐行读取 `RowPitch` 并按 `w*4` 取字节；`start_region` 用 `item.Size()` 核对截图时的显示器尺寸。`next_frame` 不再把 item 关闭当作 `TimedOut`。
- `1c5aa3e`　[录屏引擎](../apps/host/src/recording.rs)新增一次性 `RegionTarget`/`prepare_region`/`start_region`，全屏 `start()` 保留原显示器偏好与鼠标屏回退。选区用 i64 验整块包含、显示器设备名与 `rcMonitor`；原始范围通过后保留左上角并向下取偶（不足 2 像素提示重选）；倒计时结束及 WGC 前重验。`Slot`、FFmpeg `-video_size`、帧长按实际偶数输出尺寸并检查 `w*h*4`。首帧等待 10 秒超时；首个编码帧写入后向宿主发会话通知；`prepare_region` 提前校验 FFmpeg/目录。
- `13a8b4b`　[截图工具栏](../apps/host/src/surface/editor/toolbar.rs)在长截图旁加摄像机图标「区域录制」，`Action::RecordRegion` 加入 `output` 与 `dispatch`（前台、编辑态、非贴图/白板/reedit/有效选区）；白板与历史重编禁用；贴图再标注不进入允许动作。`surface/record.rs` 完成标注确认（说明马赛克/遮挡不保护视频）、选区快照及确认后重核、准备/占用校验、隐藏截图窗+`DwmFlush` 等合成（0 秒同路）。宿主经 `REGION_EVENT` + 会话 token：首帧写入 FFmpeg 后转交 `editor.hidden_home` 并销毁截图窗，首帧前取消/失败恢复窗口与标注，失败显示原因；成功才更新 `RecordingLastOutput`，最近录制沿用现有列表。不写 `last_display_id`、截图历史、剪贴板或自动保存。
- `b396a7d`　[控制条](../apps/ui/src/recording_bar.rs)按选区所在屏物理矩形和实际缩放避边，在选区下/上/右/左优先选完全位于选区外且在工作区的候选；窗口以 `show:false` 创建，设置样式与 `WDA_EXCLUDEFROMCAPTURE` 并检查返回值后才显示。无法避开且排除失败则保持隐藏并让宿主提示从托盘停止。全屏控制条同样先排除再显示。
- `186f027`　补三语截图/录制文案、工作台区域录制说明（系统声音可能包含选区外应用的声音、可在本页关闭；窗口录制等仍缺）与截图历史提示（本次不存历史不影响区域录制）。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过；UI 仍有既有未使用代码警告。未运行单测、全仓测试、CI、探针、自动化或实机录制，未启动应用、未安装、未制包或推送。

**未完成 / 待确认**　窗口录制、跨屏拼接、跟随窗口、独立选区器、麦克风/混音、录制项目/回放/剪辑导出仍未接入。需实机确认：负坐标/混合 DPI 多屏的偶尺寸裁剪与边界、首帧不含截图遮罩/控制条、倒计时中移动鼠标不影响位置、带标注确认、准备阶段停止恢复、重复启动、缺少 FFmpeg、断屏/改分辨率、暂停继续计时、控制条避让/排除/隐藏提示、系统声音与无声回退、最终 WebM 可播放及原全屏入口回归。


<a id="usage-chart-update"></a>

## 用量筛选与每日趋势改版（已纳入 20:01 的 0.9.3 Setup）

- `92faf98`、`5752823`、`eea5293`　用量的 AI 工具、模型、项目和自动刷新，以及截图历史的来源、标签，共用[紧凑单选浮层](../apps/ui/src/home/filter_popup.rs)。触发器固定宽度，候选按需准备，右侧打勾，靠边避让。10 项起显示搜索框，列表按可见行绘制。切换按钮、外点、失焦、位置变化或 Esc 收起。标签列表刷新后保留现有筛选的清除入口。Token 的含缓存动作改成一次点击的小开关。
- `c3c8c21`　[每日趋势](../apps/ui/src/home/usage/trend.rs)采用 140 逻辑像素高的窄柱、峰值日期和单位、数值刻度及独立提示。六项指标共用[趋势详情弹窗](../apps/ui/src/home/usage/detail.rs)，保留筛选与缓存口径。主图最多显示所选区间最后 90 天并说明范围，日详情可翻看更早的日期，月详情按整个区间统计。点击某天或用键盘 Enter 可进入当地当天的 24 个整点。
- [宿主查询](../apps/host/src/usage/query.rs)按本地小时、日、月分别去重会话，按当日有效价格汇总费用。无明细时的记录小时数按不同整点计。按需载入小时视图，快速翻日仅保留一个在途请求和最近选择。原始账本、日志扫描与报表格式保持兼容。既有账本的 UTC 存储粒度与用户可选的统计粒度分开，不再规划半小时视图。
- **交付边界**　上述实现和更新后的使用说明已随 0.9.3 重制包交付。跳过测试和 CI，未启动或安装。弹层边界、焦点、嵌套滚动、深浅色、DPI、趋势图效果和统计结果均待实机确认。后续用量工作包括价格行内编辑、日志增量和 DSH 继承记录口径。

## 视频录制首批接入（源码，未打包）

用户 2026-12-17 晚明确授权开始视频录制相关功能，解除原排除项。本轮把原版「录屏」独立工作台拆出首个功能闭环（全屏画面录制源码），版本号仍为 0.9.3。**未启动应用、录制设备、FFmpeg 或探针，未构建、安装、打包或推送；20:01 的 0.9.3 安装包不含本功能，全部效果待实机确认。**

- `35beb5f`　[录制设置](../apps/host/src/settings/recording.rs)保存 `RecordingSettingsV1`：帧率（原版 5/16/24/30/60，默认 24）、画质（standard/high/ultra，默认 standard）、倒计时（0/3/5，默认 3）、自定义保存目录与上次显示器；校验后接入[备份白名单](../apps/host/src/settings/data/profile.rs)与恢复默认清理。最后输出路径单独保存用于界面显示，不进入设置备份。
- `fab836f`　[录制宿主引擎](../apps/host/src/recording.rs)与[WGC 采帧](../apps/host/src/recording/wgc.rs)：只读枚举活动显示器（主屏优先、设备名标识），对所选 HMONITOR 建 `Direct3D11CaptureFramePool`/WGC 会话；输出宽高向下取偶数物理像素，实时线程取最近帧，主录制线程按设定帧率复写当前帧避免静止画面断流。按设置倒计时后启动本机 FFmpeg（优先安装目录/`tools` 下的 `ffmpeg.exe`，否则 PATH），以 `rawvideo bgra` → `libvpx`/VP8 (`-b:v 0 -crf 34/28/20`) 写入 `%USERPROFILE%\Videos\Highlighter Native\录屏\录屏-YYYYMMDD-HHMMSS.webm`（重名加后缀）。
  - 状态机未录制/准备/录制/停止/错误通过 `RECORD_STATUS=61` 打包返回，`RECORD_START=59`/`RECORD_STOP=60` 接入[宿主命令](../apps/host/src/home.rs)；托盘新增「开始全屏录制/停止录屏」与「录屏工作台」，宿主退出先停止并完成当前文件；失败时删除不完整文件并保留错误码，从未开始/立即停止不产生文件。
- `a3989a2`　[录屏工作台](../apps/ui/src/home/recording.rs)：主窗页号 11 位于截图历史之后、划词工具之前，支持侧栏导航、托盘直达、Ctrl+K 行定位；选择显示器、下拉开帧率/画质/倒计时、实时状态/计时/错误、开始/停止、打开保存目录、显示最近保存与 500ms 状态轮询，切页停止轮询不中断宿主录制。三语文案见[语言表](../crates/platform-win/src/locale/recording.rs)；`e0f0e7c` 补录屏设置的 Ctrl+K 分区定位与搜索条目。
- `c49d534`　**控制条、暂停与最近录制**：[控制条窗口](../apps/ui/src/recording_bar.rs)（`--recording-bar`，460×56，按鼠标显示器工作区顶部居中，置顶/工具窗，尝试 `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` 从录制排除）由宿主在开始录制后拉起，200ms 轮询独立 `BAR_MESSAGE` 通道，支持暂停/继续/停止、显示状态/用时/错误，录制结束约 1.2 秒后自行退出。宿主新增 `PHASE_PAUSED=6`、`RECORD_TOGGLE_PAUSE=63` 与暂停期间不写帧/不计时、恢复对齐时间轴；托盘显示「暂停录制/继续录制」，工作台新增暂停/继续按钮，并在停止后刷新最近保存的 6 个 WebM（仅文件名/大小/打开默认程序，不含项目/编辑）。
- `ebaa17c`　**系统声音回环**：[audio.rs](../apps/host/src/recording/audio.rs)在独立线程初始化 COM/WASAPI，打开默认渲染端点的共享回环流，将混合格式 WAV（`audio.wav` 临时文件）按活动时间补静音并随暂停跳过采集；视频先写 `video.webm`，结束时用 FFmpeg `-c:v copy -c:a libvorbis` 合并为目标 WebM，成功清理临时文件；无设备、初始化/写盘/合并失败均删除临时音频并回退保留无声视频。设置新增 `audio_system`（缺省字段反序列化为 true，接入工作台开关与三语；旧 `RecordingSettingsV1` 保存值兼容），默认尝试录制系统声音，无麦克风/混音。

**有限离线验证**　`cargo test -p highlighter-host --lib recording:: --offline`：**2 passed / 0 failed**（状态打包往返，含暂停相位）；`cargo test -p highlighter-host --lib settings::recording:: --offline`：**1 passed / 0 failed**（选项/校验及缺省 `audio_system` 兼容）；`cargo check -p highlighter-host --bins --offline` 与 `cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅有既有未使用代码警告）。未运行 FFmpeg/WGC/WASAPI 实机采集、UI/全仓测试、CI、探针、自动化，未启动、安装、制包或推送。

**当前限制 / 未完成（截至 `ebaa17c`）**　系统声音仅默认播放设备回环，**无麦克风、增益/混音/独立音轨**，WASAPI 或 FFmpeg 音频合并失败时静默回退无声（无逐次界面警告）；控制条无全局快捷键/打开工作台按钮，Alt+F4 关闭后录制继续但本轮不会自动重开；工作台最近文件仅目录列表，**无录制项目/模式/音轨历史、回放/剪辑/MP4 导出、区域/单窗录制、设备授权预检与失败重试页面**。依赖本机 FFmpeg + libvpx（系统声音 mux 另需 libvorbis），未随包提供。WGC/WASAPI 实机启动与权限、HDR/多屏/DPI、驱动与安全桌面、暂停时间轴与静音补齐精度、音画同步、编码实时性（尤其 4K/60fps）、控制条置顶/从捕获排除/点击命中、暂停/停止/最近文件/退出收尾及最终文件可播放性全部待实机确认。

## 本地搜索接入（源码，未打包）

用户本轮新增的实机附件对应 19:00 前已按[用量筛选与趋势改版](#usage-chart-update)处理的反馈；没有更新的实机问题。按 [DeepSeek 交接](deepseek-handoff.md)完成首批「工具设置 → 本地搜索」源码接入，版本号仍为 0.9.3。**未启动、安装、重打包或推送；20:01 的 0.9.3 包不含本功能，所有交互待实机确认。**

- `7deaa5e`　[搜索设置](../apps/host/src/settings/search.rs)以 `LocalSearchV1` 保存在当前账户注册表：匹配路径默认开、单次上限 600（100–2000，失焦或 Enter 保存并夹取）、八种排序、分类草稿与恢复、占位 `use_bundled_everything` 开关；接入[设置备份白名单](../apps/host/src/settings/data/profile.rs)和恢复默认设置。
- `4b6021b`　[宿主查询](../apps/host/src/local_search.rs)直接只读接入本机已有 Everything 实例：枚举候选、按应答/索引状态排序、`WM_COPYDATA` `QUERY2W` 查询与响应 ID/边界/字段校验、状态区分未运行/通信异常/加载中/就绪（含空索引）；最多缓存 24 组结果，通信失败重选一次，不启动/关闭或配置外部 Everything。打开文件、定位目录（带 Explorer 备用路径）和只读 Quick Look（文本 512 KiB、图片 24 MiB、JSON 格式化、目录/二进制/未知类型显示元数据）均校验绝对路径。
  - `home::LOCAL_SEARCH = 58` 追加到 `KEY_COMMANDS`（保留旧编号），默认 Alt+F 注册并受游戏模式暂停；接入[宿主命令](../apps/host/src/home.rs)、[托盘菜单](../apps/host/src/lib.rs)与子进程生命周期。
- `1d2706a`、`83317ef`　[独立搜索面板](../apps/ui/src/local_search.rs)（`--local-search-ui`）：840×620、最小 620×420，按鼠标所在显示器工作区居中、纵向 1/3 并避边；失焦隐藏，60 秒后回收进程。60 ms 输入防抖、两路路径查询、批次去重/排序、旧序号结果不回写、每页 30 条滚动或向下选中追加；分类标签、排序按钮、匹配路径开关、底部状态/计数、行内定位/复制路径、双击/Enter 打开、Ctrl+Enter 定位、Esc 先关预览再藏窗、Space 只读预览并可随上下键同步；使用主题 Palette 与三语文案（[语言表](../crates/platform-win/src/locale/search.rs)）。
- `b9fcbdb`　[主窗设置页](../apps/ui/src/home/local_search.rs)与主导航接入页号 10，显示在「划词工具」与「剪贴板历史」之间；状态展示/重新检查、打开面板、匹配路径、结果上限、内置开关说明、分类增删/保存/恢复；Ctrl+K 可定位到各设置行；快捷功能「其它」页、Alt+F、托盘和设置按钮共用同一条启动路径。

**有限离线验证**　`cargo test -p highlighter-host --lib local_search:: --offline`：**5 passed / 0 failed**；`cargo test -p highlighter-host --lib settings::search:: --offline`：**1 passed / 0 failed**；`cargo check -p highlighter-host --bins --offline` 与 `cargo check -p highlighter-native --bin highlighter-native --offline` 通过（后者仅既有未使用代码警告）。未运行 UI/全仓测试、CI、探针或自动化，未启动应用/Everything，未打包，未推送。

**未完成项 / 与原版差异**　此版本未随包提供 Everything，`use_bundled_everything` 仅保存偏好、内置启动不可用（设置页已明确说明）；未做每文件 Shell 图标、文件拖出和 Markdown/代码富文本预览（按纯文本/JSON 格式化显示）；avif 预览回退为元数据；搜索面板与设置页未实机确认布局、焦点、DPI、深浅色与 Everything 各状态；尚未纳入交付包。

<a id="feedback-093"></a>

## 0.9.3 四项实机反馈（2026-12-17，已修并重新制包）

用户用 17:14 重建的 0.9.3 安装包实机验证，报告四项问题。本轮未改版本号；修复后按用户指令于 19:00 再次构建 0.9.3 Setup（31,772,243 字节、SHA-256 `d7a1ab5dd1a8b2611f9846fc6841166bef368d0421873c635642333f0af576be`、源码 `218b0c1`）。以下四项修复均已进入当前 0.9.3 安装包，未实机确认。

1. **文本识别中文贴图显示异常。** 用户说明点击「纯文本」识别正确，问题在贴图叠加显示。对照附件截图，右侧 OCR 覆盖底色只出现 6 条，红框标出的 “SHA-256 校验文件 · / 哈希行”、“ProductVersion 为 0.9.3。”、“件。安装包未签名。” 等行保留着源图原样。原因是 [overlay.rs](../apps/host/src/surface/ocr/overlay.rs) 的 `original()` 只用 18px caption 字体测量，文本放不进 OCR 源行矩形时整体放弃重绘。
   - `6bcd6e8`：先裁掉仅用于测量的尾部空白，仍用 18px 放得下则保持原逻辑；放不下依次尝试 17/15/14/13/12/11/10px，完整放进源行矩形才填底重绘，结束后恢复原字体。极端窄行仍保留原图兜底。不修改识别文本、纯文本窗口或 OCR 结果；代价是这些行的字号会比 18px 行略小。
2. **用量页每日趋势悬浮导致布局跳动。** 悬浮某天时底部新出现一行说明，把下方卡片顶下去。
   - `434e7d5`：趋势卡固定预留 17px 高的单行提示区（始终占位，空时透明），悬浮只替换文字；`whitespace_nowrap` + `text_ellipsis` 防止窄幅折行；悬浮数据内容不变。
3. **截图马克笔与马赛克笔画有空隙。** 附件黄色高亮 U 形笔画内出现大量碎片状白洞。
   - `761e426`：根因是 [paint.rs](../apps/host/src/surface/editor/paint.rs) 的 `stroke()` 对 `WidenPath` 生成的粗折线重叠轮廓调用 `SelectClipPath(RGN_AND)` 时，DC 默认 `ALTERNATE` 奇偶填充把重叠处抵消成洞。改为 `WidenPath` 后、`SelectClipPath` 前设置 `SetPolyFillMode(dc, WINDING)`；外层 `SaveDC/RestoreDC` 自动恢复。整笔仍只建一个剪裁区并只上色一次，高亮不自我叠深；马赛克块大小、采样和边界裁切未改。
4. **点击标注工具后贴图区域出现十字指针。** 用户确认是点击标注工具后立即出现。贴图窗口的窗口类光标为 `IDC_CROSS`，而 [resize.rs](../apps/host/src/surface/resize.rs) 对 `c.pinned` 直接返回 `None`，使 `WM_SETCURSOR` 回落到窗口类十字。
   - `78da872`：贴图窗口不再回落到十字；未命中控件时为箭头，OCR/标注按钮为手型。文字标注模式命中文本时仍由 marks 分支先设 I-beam；截图编辑窗口绘制工具的十字行为未改。

**验证与未确认：** 本轮按 AGENTS 默认停止测试，未运行单元测试、自动化、程序或安装包；只运行了 `cargo check -p highlighter-host --lib --offline` 和 `cargo check -p highlighter-native --bin highlighter-native --offline`，均通过。上述四项均未实机确认；用户如果仍有问题，需说明对应图片/步骤。19:00 已按用户指令重新集中编译制包：四个 Release 入口离线编译，`build.ps1 -VerifyPayload` 核对 14 项载荷哈希，第三方声明 284 crate/210 文本；旧 34f715d 包已归档，详见下节。

## 后续优先级

新会话收到继续开发指令后，先读 [AGENTS.md](../AGENTS.md)，查看 `git status --short --branch` 和 `git log -5 --oneline`，保留已有改动。有新实机反馈时优先按用户安装的版本修复。没有新反馈时，按用户指定的顺序先对齐录屏功能、界面与交互，差异见[本轮记录](progress.md#recording-editor-alignment)。后续再处理 FFmpeg 和 Everything 分发资源、数据迁移及其余原版差异。历史测试安排不再执行，构建与打包等待用户明确要求。

### 用量页已接入（待实机确认）

用量页在 2026-12-17 已按[专项交接](usage-handoff.md)接入源码；当前源码已含用量、本地搜索与录屏首批（20:01 交付包仍只含原 10 个入口）。已实现入口、默认关闭授权、Codex/DSH/OpenCode 三来源、六项指标、趋势与热力图、项目和会话、技能与工具、价格、导入导出及快照；详见[用量页接入记录](#usage-delivery)。[20:01 重制包](#usage-chart-update)已含六处悬浮菜单和趋势改版；增量游标与 DSH 继承口径已按 P1-7 补齐（`4096e08`）。价格行内编辑、来源信息、键盘提示、导入边界与用量备份范围已按 P1-8 补齐（`31f7df2`）；P1 阶段完成，后续按清单进入 P2。

### 截图、文档与语言的后续细节

1. **本机识字。** 共享识别、PaddleOCR v4、Windows 回退和[设置](../apps/ui/src/home/ocr.rs)都已接入源码。对照原版 `main/services/ocr-service.js`、`native/ocr/src/main.rs`，继续处理[识别结果](../apps/host/src/local_ocr.rs)的多栏阅读顺序、竖排文字和[表格](../apps/host/src/table.rs)的跨列合并。关注长图重叠区中位置缺失或框中心偏移时的漏行与重复。保持可取消、按需处理和原图定位。不要启动原版服务或写原版目录。
2. **文档细节。** 对照原版 `recognition/recognition-document.js`、`shared/document-recognition.js`，继续对齐混合段落的行内公式、金额和代码样例，以及复杂公式和文字定位。标题级别与公式定界符已接通。保留多图来源编号、选区确认和受限预览。离线文字有变动时不得把旧行位置套在新内容上。
3. **界面语言。** 继续处理底层错误、状态提示和已打开菜单的语言更新。截图历史从最新版本进入编辑，首张截图保持原版合成图行为。无需再开发已完成的 Ctrl+Shift+S 副本。

### 后续缺口

[后续开发清单](development-roadmap.md)按 P0 日常录屏、P1 本地搜索与录制编辑及识别和用量、P2 迁移与更新等列出代码入口、依赖和完成条件。

以 `F:\workspace\Highlighter` 源码为只读参照，换机可用[固定版本源码](usage-handoff.md#先定位两个仓库)。保持原版布局、样式、快捷键和交互。保留单张贴图手动穿透，翻译失败保留原文和位置。单屏与多屏均须正常启动，托盘菜单跟随点击位置，普通启动不加 `--secondary`。

**资源优先用于开发。** 默认跳过测试和 CI，不采样、不启动程序。用户明确要求交付或允许里程碑打包时再集中构建，由用户自行安装。按功能小粒度本地提交。上次推送已完成，后续推送需另有用户指令。交接时更新本页的源码进度、未交付项和下一步，保留用户的实机记录。

<a id="usage-delivery"></a>

## 用量页接入（2026-12-17，本地未推送）

本轮按[用量页专项交接](usage-handoff.md)完成源码接入，版本号仍为 `0.9.3`；随后按用户指令重新构建了含用量页的 0.9.3 Setup（见下）。未启动应用、未安装、未推送。一级入口 **10 / 11**，仅剩本地搜索；设备电量、视频录制、独立 AI 对话页和独立翻译页等排除范围不变。

本轮本地提交在 `0fd767e` 之后：

- `12e96dd` 用量宿主核心：授权设置、UTC 半小时桶账本、24 个月保留、本地时区日历日、版本化单价、汇总/日表/小时/排行/热力/明细查询。
- `db8cf73` Codex、DSH、OpenCode 三来源文件发现与解析、逐文件贡献缓存、扫描合并与合成数据单元测试。
- `2437b05` 按原版 `usage-daily-aggregate` v1 导出 CSV/JSON、导入校验预览、快照去重/日期重叠拒绝/240 上限与独立存储。
- `e7bc6e6` 主窗用量页面、原版布局的仪表盘组件、三语文案与 Ctrl+K 设置搜索条目。
- `adb10c0` 切换数据根目录时保留 Native 用量账本与快照（不纳入可选备份模块）。
- `d247679` 扫描进度按 250ms 节流上报，覆盖条显示来源、进度和文件数。
- 收尾小提交：`aa57a65` 清除用量后移除旧 `.bak`/快照并补测试，`7500499` 切换筛选时清除定位高亮，`53e2c24` 同步测试计数与清除记录。

### 0.9.3 Setup 再次重制（19:00，含四项实机反馈修复）

- 19:00 历史构建 · **31,772,243 字节** · 未签名。SHA-256 为 `d7a1ab5dd1a8b2611f9846fc6841166bef368d0421873c635642333f0af576be`，ProductVersion 0.9.3。
- 程序与文档源码为 `218b0c1`（含 `6bcd6e8`、`434e7d5`、`761e426`、`78da872` 四项反馈修复）。四个 Release 入口离线编译，`tools/setup/build.ps1 -VerifyPayload` 以 7-Zip 解开并核对 **14 项载荷哈希**通过；第三方声明 **284 个 crate、210 份文本**，geo-types v0.7.19 与 seahash v4.1.0 仍缺独立许可文件。未运行测试、CI、应用或安装程序，未推送。
- 前次 17:14 的 34f715d 包（31,768,543 字节、`dda1db8b220910c324a57f96a628126bf0dd74f523dbf65692f35585b37ceece`）与 41fc412 首次交付包均已移存 `dist/history/0.9.3-34f715d/`、`dist/history/0.9.3-41fc412/`，未覆盖历史文件。

### 0.9.3 Setup 前次重制（17:14，已归档）

- [前次 0.9.3 安装包（17:14，已归档）](../dist/history/0.9.3-34f715d/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/history/0.9.3-34f715d/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · **31,768,543 字节** · 未签名。SHA-256 为 `dda1db8b220910c324a57f96a628126bf0dd74f523dbf65692f35585b37ceece`，安装程序 ProductVersion 0.9.3。
- 程序源码为 `34f715d`（含上述用量页提交与文档）；使用说明已含[用量页章节](../docs/tools-guide.txt)。先离线编译四个 Release 入口，再运行 `tools/setup/build.ps1 -VerifyPayload`；NSIS 用 7-Zip 解开安装包，**14 项载荷哈希全部匹配**。
- 第三方声明覆盖 **284 个 crate、210 份文本**；geo-types v0.7.19 和 seahash v4.1.0 仍缺独立许可文件。未运行测试、CI、应用或安装程序，未推送。
- 前次构建保留的 41fc412 版本（29,575,751 字节，摘要 `79318405f6240794b6bf0f5e358d20708f58a126ee0c9b254bcf5fb785c13569`）原样移存 `dist/history/0.9.3-41fc412/`，保留安装包与同名 `.sha256`。两次历史包均见[最近交付和安装说明](#最近交付和安装说明)。

### 已实现

- **入口和授权**：[主窗](../apps/ui/src/home.rs) `PAGES` 新增索引入口 9，侧栏顺序 `[0,6,1,2,9,7,3,4,8,5]`；授权存 `UsageEnabled`（默认关闭，纳入设置备份/恢复与重置）。未开启时只显示同意页和已存覆盖状态，不枚举日志；首次进入及仅从搜索跳转都不会触发扫描。启用后首屏隐藏重复大标题并保留可访问名称，默认近 7 天。
- **三来源**：[宿主](../apps/host/src/usage/mod.rs) 直接以 Rust 读取 Codex `rollout-*.jsonl[.zstd]`、DSH `session[.vN].jsonl[.zstd]` 多帧压缩与普通 JSONL、OpenCode SQLite 的 `message`/`session_message` 及 `part`；只读，有限忙库重试。文件未变则复用缓存，变更文件重算并替换其绝对贡献，重复刷新不翻倍、追加只计新增、损坏/半行不计数（标 `partial`）。
- **账本与隐私**：`<data root>/usage/usage.json`（原子替换并留 `.bak`）保存账本、游标、来源状态、价格与明细索引；`snapshots.json` 单独保存导入快照。UTC 半小时桶以 `(source, model, hour_start)` 合并；24 个月 UTC 月初保留裁剪。只存最少展示信息：原始会话/项目 ID 与目录先做稳定匿名散列，不存提示词、回复、命令参数或原始完整路径。
- **查询**：`TimeZone::Local` 走 Windows 时区换算（测试可用 UTC/固定偏移）；今日、近 7/30/90 天、全部（24 个月）和自定义（含首尾、最多 800 天日期差、拒绝未来/逆序）统一。提供六项指标所需数据、日表（零填充到今日、只显示活跃日）、星期×24 小时热力图、按需 52 周日历热力图、来源/模型排行、项目/会话/技能/工具明细、活跃时长（相邻事件 0<间隔<300 秒）、中位/P90、滚动窗口及按生效日逐模型的费用（缺价不计作免费，五态区分）。
- **仪表盘**：[视图](../apps/ui/src/home/usage/view.rs) 按原版顺序实现工具栏（6 个周期、自定义日期、导出/导入、刷新、自动刷新 1/5/15 分钟/关闭）、来源/模型/项目筛选、状态横幅与扫描进度、六项指标（含缓存开关）、可切换指标的趋势卡与悬浮说明、项目和模型前五（点击筛选）、小时/52 周热力图、最耗会话（排序/搜索/8→100）、技能（5→64）、工具调用及分类（8→64）、每日表（日期升降序、8 列）、价格编辑、快照列表与导入预览、折叠数据来源覆盖条和清除确认。容器最大宽 1320px、卡片 12px 圆角/内距、10px 间距、460/670/419 响应规则、趋势图高 86px 与日表上限 330px；图表用 `#6978b3/#e6e6ed`（浅）与 `#a7b4ff/#2d2e33`（深）。
- **价格与交换**：版本化人民币/百万 Token，生效日匹配、缓存写入缺省用输入价、0 为真实零价、最多 100 条并拒绝重复版本；JSON/CSV 导出仅含聚合数据，导入必须通过 `snapshotId` 重算校验；同快照幂等、异快照日期端点相交拒绝、相邻日可用、240 份上限；确认导入不会并入本机扫描总数；清除会移除账本、明细与导入快照但保留来源文件和价格。
- **搜索与语言**：Ctrl+K 新增用量、刷新、覆盖状态、热力图、聚合快照、自定义区间、模型单价等定位条目（仅定位，不启用授权、不改变筛选/不执行操作）；从原版抽取 279 条 `config.usage.*` 三语文案与中文可搜索标签，新增 `locale::usage_text` 供简体界面也显示中文原文案。
- **数据根迁移**：目录迁移/恢复保留 `usage` 目录中 `usage.json`、`usage.json.bak`、`snapshots.json`；不保存其他日志，不将用量纳入 0.9.3 的可选备份模块清单。

### 有限测试（合成/脱敏数据，离线）

- `cargo check -p highlighter-host --lib --offline`：通过。
- `cargo check -p highlighter-native --bin highlighter-native --offline`：通过（仅既有 warning）。
- `CARGO_TARGET_DIR=.tmp-usage-notes\target-dshopencode cargo test -p highlighter-host --lib usage:: --offline`：**20 passed，0 failed**（29 filtered out；codex 6、dsh 3、opencode 2、exchange 6、scan 2、store 1）。
- `rustc --edition 2024 --test apps/ui/src/home/usage/format.rs -o .tmp-usage-notes\format-tests.exe` 后运行该 exe：**14 passed，0 failed**（格式化、费用五态、热力等级、月汇总等纯函数）。
- 用固定原版交接的**合成**夹具在只读临时测试中核对 `scan_all`：11 个桶、总计 52,590 Token、`conversation_count` 12、Codex 30,250，和 golden 汇总一致（临时测试未提交，未读取任何真实会话）。
- 没有运行全仓测试、CI、探针、基准、自动化交互或 UI 自动化；没有启动应用/原版、安装或打包。`cargo test -p highlighter-native --bin highlighter-native home::usage::format::` 的测试编译会被**未改动的既有** `apps/ui/src/clipboard/navigation.rs:312,315` 的 `Stop::Collect`/`Stop::Media`（枚举无此变体）阻塞，因此 UI 格式化单测改用上面的 rustc 独立验证。

### 未完成项 / 与原版差异（需实机反馈后再收尾）

- **增量粒度（P1-7 已补齐，`4096e08`）**：Codex/DSH 纯换行 JSONL 使用持久化游标与解析检查点，追加时仅读取新增行及首/中/尾 4 KiB 前缀指纹窗口；截断、替换、尾部未换行、压缩日志或检查点失效时回退整文件重建贡献并替换旧贡献；重复刷新命中 stamp 缓存不重读也不重复计费。OpenCode SQLite 仍按 stamp 整库读取。
- **DSH seed 继承（P1-7 已核对，`4096e08`）**：seed 区段、`inherited=true` 事件及低 `seq` 记录在桶层与明细层统一排除，总账与明细只统计 seed 后新增用量；固定合成夹具 `isSeeded=false`，金标总量不受影响。真实分叉日志效果待实机确认。
- **统计粒度**　19:00 的历史包仍有「30 分钟」标签。[20:01 的 0.9.3 Setup](#usage-chart-update)已统一为小时、天、月，待实机确认。
- **价格编辑器布局（P1-8 已补齐，`31f7df2`）**：单价表改为行内编辑并保留草稿，增加字段级校验与错误高亮；实际布局/焦点/三语提示待实机确认。
- **趋势和来源区**　20:01 的重制包已纳入聚焦可见提示、浮层与键盘遍历，待确认。部分计价以橙色区分。P1-8 已补来源日志大小、Native 数据库大小、具体本地时区名与相对扫描时间（`31f7df2`），并新增全局键盘提示与小时热力图方向键导航。
- **数据根/备份（P1-8 已扩展，`31f7df2`）**：迁移/恢复未选择用量模块时仍按白名单保留 `usage.json`、`usage.json.bak`、`snapshots.json`；可选备份模块新增「用量统计」，仅备份账本与导入快照，排除原始 CLI 会话日志，恢复按文件替换不合并。
- **未做实机确认**：GPUI 实际布局/响应式/DPI/深浅色、窗口滚动与嵌套滚动、文件保存/打开对话框、自动刷新与进度冒泡、长日志性能和解压/锁冲突、Windows 本地时区 DST 换算、三语切换、Ctrl+K 定位的滚动位置等全部待用户安装后确认。

## 0.9.2 后本地开发

上轮完成多图文档、公式与定位、历史副本。本轮没有新增实机反馈，按用户要求优先推进本机 OCR 和设置。开发期间保持工作区版本号和本机安装不变。以下改动已推送，随后随 0.9.3 安装包集中编译；未实机确认。

### 本机 OCR 与设置

- `13b7ce6`、`d234fa3`、`84ac8e4`　[独立进程](../apps/ocr/src/main.rs)使用 PaddleOCR v4 中英移动版和动态加载的 ONNX Runtime。小图放大、方向回滚和置信度过滤对照原版实现。[宿主](../apps/host/src/local_ocr/paddle.rs)按进程复用一条私有管道，通过 Windows 作业管理生命周期。预热仅由托盘发起，连续开关合并处理。开启预热时空闲 5 分钟释放，其他调用空闲 10 秒释放。缺少组件或引擎故障时回退 Windows OCR，30 秒后下次识别可重试。正常无字、低分过滤、取消和超限均不触发回退。
- `4ec78a3`、`ae1e757`、`d7fa9f5`、`c2defc0`　「截图与录制 → 文本识别」沿用原版顺序。模块关闭时可点「前往开启」原地启用。资源可用时显示识别模型、运行状态、方向检测（默认关）、启动预热（默认开）、最低置信度（默认 0.30，步进 0.05）和识别后操作。资源缺失时显示系统回退与已安装语言。文件可用和托盘引擎已加载分开标识，按消息更新。设置接入 Ctrl+K、三种界面语言和备份恢复。
- `e11e098`、`4e3638d`、`e56865f`　[图像处理](../apps/host/src/local_ocr/image.rs)按原图绝对像素裁剪和回映。衍生输入最多 900 万字节，未缩放且不超过 300 万像素的选区保留 RGB，大图使用灰度和面积缩放。竖向长图最多串行分六段，重叠处按行框中心归属，整张图使用同一引擎和参数。共享行文本上限 2048 块、96 KiB。无法定位的行保留文字。历史索引用最长边 2048 像素的独立灰度图，不会自动重建旧索引。
- `73d4cdd`、`9c1b92b`、`21a704d`、`54601f8`、`6e7e657`　[贴图](../apps/host/src/surface/ocr.rs)、[历史索引](../apps/host/src/surface/gallery/index.rs)、[剪贴板](../apps/ui/src/clipboard/ocr.rs)和[文档](../apps/ui/src/document/local.rs)共用本机识别。贴图与局部补识别按实际区域取图，关闭或切换目标时取消失效任务。方向或置信度改变后再次对剪贴板图片识字会重算，失败保留旧索引。本机文档失败可按选区重试或手动输入。
- `ff37a9a`、`c4ec29e`、`26eaad3`　表格和智能拆图复用 Paddle 文字块或 Windows 词框，随宿主和图片切换取消请求。剪贴板表格确认保存后保留写入流程。
- `b53271c`、`376790b`　[安装脚本](../tools/setup/build.ps1)增加独立工作区的 `highlighter-ocr.exe`、三份模型、一个 DLL 和两份声明。仍可手选目录。0.9.3 交付时已按[资源说明](../apps/ocr/README.md)准备六个输入并纳入安装包，清单合计 14 项。进程加载、运行库兼容性、安装升级和实际识别效果均待实机确认。

### 文档格式与公式

- `fa30fbe`、`7b8bb9f`、`fa39126`　[布局解析](../apps/host/src/ai/vision/layout.rs)保留 JSON 和 Markdown 的 1–6 级标题、行内与独立公式，区分回答包装和正文代码围栏。[公式编辑](../apps/ui/src/document/formula.rs)、复制和导出识别完整的定界符。增加组合数与多行对齐预览，线性复制区分运算符、正负号和文本。单美元符号按上下文判断，价格与公式仍可能混淆。未实现完整 TeX。

### 多图文档

- `8ea517a`、`515f99c`、`924c302`　[宿主](../apps/host/src/surface/split.rs)沿用截图工具栏「文档识别」。原版有多来源确认列表，截图入口通常传单图。Native 允许在确认前重复使用该入口向同一窗口追加截图。[私有管道](../crates/platform-win/src/session/document.rs)复用原有连接，追加前检查余量和预览状态，沿用遮挡后的识别图。接收失败保留原截图，不关闭已有文档。二维码和拆图仍是单次传送。
- `155250a`、`33724ed`　[源图](../apps/ui/src/document/sources.rs)及[确认列表](../apps/ui/src/document.rs)各限 12 项，原始 BGRA 合计最多 128 MiB。只留一张最长边 1600 像素的源图预览，插图缓存限制 8 项、合计 4194304 像素。新图默认整图。框选局部时保留整图并提示，移除整图后可从源图菜单重新框选。确认按钮随源图变更重置，确认后释放没有入选的源图。按确认顺序串行识别，重试和[导出](../apps/ui/src/document/export.rs)使用对应源图与绝对像素范围。

### 公式和定位

- `62f5fbd`、`7ae2b8a`、`c532fb7`　[本地公式](../apps/ui/src/document/formula.rs)支持矩阵、分段、对齐、上下标、分式、根式、重音和定界符等常用 LaTeX 结构。限制解析深度、节点与表格大小，未实现完整 TeX。超限或不支持时保留输入，线性转换失败则复制源码并说明。公式与 Markdown 复制共用实际剪贴板写入结果。
- `0fa2c64`、`67afea7`　[本机识字](../apps/ui/src/document/local.rs)沿用原版单选区单段落。将词框映射到原图，点文字行在结果中选中，光标和选文联动高亮。位置缺失时保留文字，内容改变时停止沿用原行定位。接入共享识别后，超过 2048 块或 96 KiB 时返回超限提示，可调整选区或手动输入。[插图](../apps/ui/src/document/results.rs)从正文或公式转换后不把隐藏的原内容写进 Markdown 图片说明。

### 截图历史和贴图

- `2746884`　[历史编辑](../apps/host/src/surface/reannotate.rs)中 Ctrl+Shift+S 创建独立记录，成功后切换标题和后续编辑目标。确认存在较新版本时，保存可选择另存或保留当前编辑。来源已删除、被替换或占用时不自动新建。后台复制和贴图写历史遇冲突仍提示失败。
- [副本](../apps/host/src/surface/gallery/revision.rs)的首版可在 PNG 私有块内携带当前 Windows 账户保护的底图和命令，后续版本只依赖本副本。含遮挡、马赛克、越界文字或底图超过 32 MiB、压缩后超过 8 MiB、成品像素超过 120 MiB 时仅保存合成图。普通 PNG 导出不带私有块。历史 PNG 可见像素仍为明文，旧版本仍可能包含敏感信息。
- `043d5bb`　原版 `capture/capture.js` 的 `buildPinEditableSnapshot` 在「本次不存历史」开启时不传贴图底图，`main/domains/capture/index.js` 的 `pullPinEditable` 在历史写入前移除贴图编辑快照。Native 同步限制跳过记录时的内存底图，首次截图笔迹仍合成，不持久化遮挡前的原始像素。

## 0.9.1 四项实机反馈

用户实际安装 0.9.1 后报告以下问题。0.9.2 包含下列修改，尚无新版实机确认。

| 用户反馈 | 0.9.2 源码处理和边界 |
|---|---|
| 1. 贴图滚轮缩放大幅抖动 | `700f8d7` [普通贴图](../apps/host/src/surface/zoom.rs)尽量固定当前左上角，实时贴图沿用鼠标锚点。修正图库初始倍率、跨屏和边缘约束，窗口改变尺寸时同步绘制，避免每档重置 DWM 圆角。静态贴图预合成最多临时占用 8 MiB，大图直接绘制。连续滚轮、混合 DPI 和半透明贴图的实际表现待确认。 |
| 2. Winc 编辑器鼠标划词仍不生效 | `6a80a4d`、`7b70ece`、`86cebf0` [划词读取](../tools/paste-lab/src/bin/selection-toolbar/uia.rs)兼容 UIA 文本接口的两种获取方式，允许唯一有效选区附带空插入点。仅鼠标手势补查松开点及原生窗口控件。仍需核实非密码属性、选区位置、焦点及选文。未改变快捷键触发，未加入模拟复制。Winc 的限制见下文。 |
| 3. 剪贴板搜索框右上、右下溢出 | `e2a90e9` [搜索框外层](../apps/ui/src/clipboard.rs)负责绘制圆角背景，[内部输入框](../apps/ui/src/input.rs)使用透明底色，右侧留 11 个逻辑像素。 |
| 4. 截图缺少原版自动吸附 | `a27aec2`、`d82f678` [截图窗口](../apps/host/src/surface/smart.rs)在遮罩显示前按层次记录可见窗口。悬停选取控件，滚轮向上扩大、向下缩小，单击确认，直接拖动切回手动框选。F6 重选，Ctrl+A 保留全屏。沿用最小 8 × 8 物理像素限制。 |

**Winc 证据。** 用户已打开 Winc。只核对进程名 `winc.exe` 和 Windows 安装记录 0.2.991，未操作编辑器、获取文档或探测运行时 UIA。安装记录可能与实际运行版本有差异。Winc v0.2.991 [选区发布模块](https://github.com/DEEIX-AI/Winc/blob/v0.2.991/crates/winc-app/src/app.rs#L20-L22)和[窗口发布调用](https://github.com/DEEIX-AI/Winc/blob/v0.2.991/crates/winc-app/src/app/lifecycle/window.rs#L977-L980)在正式版仅面向 macOS 和 Linux。若 Windows 编辑区没有提供可复核的 UIA 文本选区，Native 无法从鼠标手势确定选文。[空选区也会复制整行](https://github.com/DEEIX-AI/Winc/blob/v0.2.991/crates/winc-app/src/app/editor/editing.rs#L610-L633)，不能以剪贴板变化代替选区证据。

**截图资源边界。** 静止 40 毫秒后按需复用 `selection-toolbar.exe --capture-regions` 的[无界面分支](../tools/paste-lab/src/bin/selection-toolbar/regions.rs)。[私有管道](../crates/platform-win/src/session/regions.rs)只传窗口身份、点和矩形，最多一个在途请求，忽略过时结果。控件查询超时或不可用时保留窗口、客户区和手动框选。按下鼠标、全选或关闭时释放辅助进程。贴图、白板和历史再编辑不启动该查询。

## 0.8.0 新增五项实机反馈

以下现象由用户在安装 0.8.0 后报告。源码修改基于 0.9.0，再加上前一轮的[划词结果窗调整](#080-实机反馈与划词结果窗调整)。现场的剪贴板占用来源和截图时序尚未确认，五项实机效果均待确认。

| 用户反馈 | 0.9.1 源码处理 |
|---|---|
| 1. 划词浮条有锯齿，结果窗在底层 | `603acca` [浮条](../tools/paste-lab/src/bin/selection-toolbar/paint.rs)按选区屏幕的 DPI 计算圆角和图标边缘的透明度，保留原按钮热区。`995538b` 点击后通过已核验的宿主进程传递前台权限，[结果窗](../apps/ui/src/answer/native.rs)创建与托盘恢复时主动前置。手动置顶仍独立。Windows 仍可能限制切换前台。 |
| 2. 剪贴板历史无法记录，提示「剪贴板繁忙，请稍后再试」 | `a59414a` [读取](../apps/ui/src/clipboard/native.rs)遇占用后最多追加 7 次尝试，累计计划等待 650 毫秒。每次复核授权、序号和来源，保留隐私过滤。`f6dcde9` [刷新](../apps/ui/src/clipboard.rs)可接续同一次读取，或补读仍有效的失败记录。空列表首条记录直接显示。持续被占用时仍会失败。 |
| 3. 调整托盘菜单 | `3ffffce` [托盘](../apps/host/src/lib.rs)移除「截图工具栏显示取色」，主窗设置保留该开关。「打开主界面」固定在「退出」上方。 |
| 4. 开启隐藏后仍截到主窗，取消后主窗没恢复 | `f3d8a2c` [主窗线程](../apps/host/src/home/capture.rs)确认隐藏，宿主等待桌面合成后取图。关闭、取消和失败按本次请求恢复主窗，原已隐藏或最小化的窗口不弹出。主窗开关明确发送开或关，避免托盘状态改变后再次反转。 |
| 5. 任务栏图标与托盘不一致 | `f10170c` [宿主和界面程序](../apps/windows-icon.rs)都把托盘使用的 `Highlighter-Native.ico` 嵌入 1 号图标资源。GPUI 注册窗口类和托盘加载图标时均读取该资源。安装目录仍带同一份图标，快捷方式继续引用它。 |

## 0.8.0 实机反馈与划词结果窗调整

用户在 0.8.0 实机安装后反馈两个窗口风格不同。0.9.0 交付时，划词结果窗仍保留系统标题栏，内部标题和标签重复显示同一功能名。

`a12fe91` 让[划词结果](../apps/ui/src/answer/surface.rs)和[剪贴板历史](../apps/ui/src/clipboard/chrome.rs)共用[窗口控件](../apps/ui/src/panel_chrome.rs)。划词结果窗改用单行可拖动标题栏，标签显示当前工具，状态栏显示生成状态和可用时的追问计数。追问框、内容边框、按钮、提示和底栏沿用剪贴板样式。保留置顶、未置顶时失焦隐藏、窗口尺寸记忆、文本选择和多行追问。两窗仍分别处理关闭操作。

本项初次提交时未打包，已随 0.9.1 交付。显示效果与操作待用户实机确认。

## 0.9.0 划词、剪贴板和截图历史

- `9c89f48`　[浮条取文](../tools/paste-lab/src/bin/selection-toolbar/uia.rs)先看焦点与手势起点命中元素，再分别找文本容器，交替向上查找各最多 16 层，两路共用 700 毫秒软时限。保留来源窗口、明确非密码、选区与手势位置及点击复核。未开启剪贴板兼容模式时禁止模拟复制。本轮未改[宿主监听](../apps/host/src/tools/gesture.rs)。开机未触发及 Codex 输入栏可取词、会话记录不行的现场原因仍未确认。
- `f35db6b`、`9e03606`、`0533e8e`　对照原版 `clipboard/clipboard.js` 和 `clipboard/clipboard.css`，设置页另见 `config/routes/clipboard.js`。[异步搜索](../apps/ui/src/clipboard/search.rs)和[筛选定位](../apps/ui/src/clipboard/updates.rs)按记录 ID 恢复仍命中的选中项和视口。Ctrl+J 被打断不选无关记录，不触发粘贴。三页共 150 条。[详情](../apps/ui/src/clipboard/sheet.rs)及已显示识字结果最多高亮 128 处。文本及文件路径最多展示命中附近 64 KiB，整条复制用原件。重开上一条文本或文件详情恢复滚动偏移，换词和隐藏时清除。宽度改变后可能换行。
- `a37df37`、`cec6948`、`a5f8fa6`　[图库](../apps/ui/src/home/shots.rs)打开当前修订，按原图坐标恢复[标注对象和成品样式](../apps/host/src/surface/editor/layers.rs)。保留图层顺序和序号，重置选中和撤销。最多 2048 个对象、65536 个路径点、6 MiB 标注数据。含实心遮挡、马赛克或越界文字的版本仅保留合成图。**原图和旧版本仍可能含有遮挡前的信息。**
- [标注存储](../apps/host/src/surface/gallery/layers.rs)在历史 PNG 内写入 `hnED` 块，压缩后用当前账户 DPAPI 保护，关联文档、版本、合成图和底图摘要。PNG 像素仍为明文。旧图和没有标注块的图直接按合成图打开，无法解密或底图不匹配时尝试打开当前合成图。图库和宿主共用新版 `HLEDIT03` 传输格式，需一起升级。[修订保存](../apps/host/src/surface/gallery/revision.rs)核对版本和底图再发布，重复保存相同标注不增加版本。原图与修订合计目标 20 份，底图占用版本名额，文件占用时延后淘汰。标注随 PNG 删除、迁移和备份，两种 Native 备份继续适用。
- `ba38bc7`、`c239529`、`1301e4b`　Ctrl+S 保存当前修订，工具栏另存 PNG、普通复制和贴图可在同一条记录追加修订。[退出历史编辑](../apps/host/src/surface/reannotate.rs)时有改动可保存、放弃或取消，关闭历史时只确认是否放弃。写入冲突保留原版本。另存、批量导出和剪贴板图片不携带标注块。「地址」仍指向完整的本机历史 PNG。回退 0.8.0 只能操作合成图，旧版淘汰修订可能移除新版依赖的底图。

## 0.8.0 新增功能

### 通用 → 界面语言

- `04ee419`、`7052a08`、`559da6a`　对照原版 `config/routes/settings.js` 和 `shared/locales/config.js`。[通用页](../apps/ui/src/home/general.rs)可选简体中文、English、繁體中文，默认简体中文。[Ctrl+K](../apps/ui/src/home/search.rs)保留简体中文检索，也支持当前语言和 language。选择写入当前用户的 `InterfaceLanguage`，接入[设置备份与重置](../apps/host/src/settings/data/profile.rs)。
- [共享语言模块](../crates/platform-win/src/locale.rs)按进程缓存选择，变更时[通知已打开窗口](../apps/ui/src/window_frame.rs)，不轮询。主窗、托盘、划词浮条与结果、剪贴板、截图和贴图、识别子窗等已接入。保留输入内容和窗口识别名。部分已打开的弹出菜单需要重开，底层错误和既有状态提示仍可能显示简体中文或旧语言。

### 系统与数据 → 单文件加密备份

- `1e7a9c8`、`57fafad`　[备份界面](../apps/ui/src/home/system/backups.rs)支持可选密码、显隐、导出和导入。选择文件只预览，核对版本、模块和数量后再点「恢复备份」。离开页面清除密码和单文件预览。保留「创建目录备份」。
- [Native 单文件格式](../apps/host/src/settings/data/backup/archive.rs)为 `.hnbackup`。文件按 1 MiB 分块，数据块和清单均由当前 Windows 账户的 DPAPI 保护，导出不创建明文暂存目录。可用密码附加保护，密码无法找回。**设置密码也不能跨账户恢复，不兼容原版 ZIP。** 上限仍为 24,000 个数据文件、12 MiB 清单。
- `bc8a88a`　确认恢复后重新核对清单，宿主停写后独占写入并核对文件摘要。回滚时按文件身份清理，保留旧数据目录。强制退出仍可能留下部分文件。**普通目录备份及恢复后的本地截图、缩略图、标签和识字文字仍为明文。**

## 0.8.0 同包交付的前期改动

### 通用外观和系统设置

- `05adcbb`、`6662a8f`、`18f45a3`　[皮肤图片](../apps/ui/src/home/general/skin.rs)可选择、输入本地路径或清除，居中铺满主窗。透明度可拖动调整，范围 0–100%，默认 18%。读取 PNG、JPEG、WebP、BMP 静态画面，文件上限 32 MiB，像素上限 16,777,216。后台解码后仅缓存长边不超过 1600 像素的图，调到 0 时释放。
- `ba7ac23`、`1c298a5`　[自定义 CSS](../apps/ui/src/home/general/style.rs)支持主窗配色、圆角和深浅主题规则，例如 `:root { --primary: #1565bf; }`。只解析受支持的选择器和属性，最多 16 KiB。无效规则保留上次有效样式。Ctrl+K 可定位外观设置。设置备份包含透明度和自定义样式，图片及路径只留在本机。
- `bf07a81`、`f113b9d`、`7a6b426`、`cdd76ec`　[系统与数据](../apps/ui/src/home/system/bridge.rs)可启停[翻译代理](../apps/host/src/proxy.rs)，设置随应用启动、监听范围、端口和上游 API，复制沉浸式翻译配置。首页「其它」可切换，支持录入全局快捷键，默认未绑定。托盘仅在运行时显示停止入口，失败时显示错误。参照原版 `main/services/translation-proxy-service.js`。`1d6d4d4` 已将 Index-Translate 来源和许可纳入 0.8.0 的第三方声明收集脚本。
- **代理默认关闭。** 启用后默认只监听 `127.0.0.1:8080`，选择所有网卡需确认，能访问该端口的客户端无需鉴权。上游留空使用 `https://index-translate.bilibili.com/v1`。转发请求正文和客户端提供的 Authorization，不读取模型设置的密钥。保存上游后从下一次请求生效，配置丢失或无效时拒绝转发。监听范围和端口需重新启动代理，复制配置使用当前监听端口。设置备份排除代理配置。
- 代理按事件等待连接，最多并行处理 6 个请求，正文缓冲共用 32 MiB 配额，支持流式响应。停止时关闭本地连接，已发出的请求无法收回，正在等待 WinHTTP 的工作线程可能到超时才退出，仍计入并发上限。
- `9192cd4`、`bbb8694`　[中断备份清理](../apps/host/src/settings/data/backup/pending.rs)从「系统与数据 → 备份来源目录」选择具体目录，预览后可点「删除未完成备份」并确认。只处理本版创建且可验证的未完成目录。每批最多 64 个文件，用当前账户保护的 `Highlighter-Native.pending` 记录归属。删除前核对目录、文件身份和 SHA-256，按句柄删除。无凭据的旧备份、链接、来源不明或有改动的文件拒绝清理。没有后台扫描。取消或中途失败时已删除的文件无法撤回。

### 截图和剪贴板

- `d954d51`、`42e75c1`、`bf612d7`　[截图历史](../apps/ui/src/home/shots.rs)以原图为一张卡片，编辑后保存、复制或贴图可追加[版本](../apps/host/src/surface/gallery/revision.rs)。保留原图和最近 19 份修订。标签、勾选和排序按文档，缩略图和识字索引按版本。预览用左右方向键切换，Ctrl+C 复制所看版本的完整图片。删除文档会删除所有版本。另存的图片保留。
- 修订存为带 `-v00000002` 等后缀的合成 PNG，不能重选旧笔迹。原图不改名，回退 0.7.0 后旧程序看不到修订。保存时检查版本冲突，成功后通知可见图库更新。
- `91cae5d`、`bfe7dea`　[剪贴板](../apps/ui/src/clipboard/navigation.rs)滚轮和键盘可向前、向后翻页，缓存三页共 150 条。删除旧页条目或取消置顶时保留视口，不把选中状态转给相邻条目。
- `b811097`、`2b43241`、`c595e0f`、`43507a9`　剪贴板和划词结果共用[主题配色](../apps/ui/src/palette.rs)，改进深色输入框显示。紧凑模式将文本和文件行高从 64 调为 52 个逻辑像素，图片网格保留原尺寸。图片预览与提取文字窗口补齐标题栏拖动区，操作按钮独立响应。

## 0.7.0 实机反馈与源码处理

0.5.1 的工具栏图标锯齿、悬停闪烁、贴图边界、翻译质量和排版、标注时整屏闪烁均已做过修改并随包交付。用户没有逐项确认。下表记录用户安装 0.7.0 后的新反馈。该版程序源码到 `19d11c2`，随包说明到 `9dc4b1f`，交付记录为 `7586110`。

| 用户在 0.7.0 中遇到的现象 | 0.8.0 已包含的修改，实机待确认 |
|---|---|
| 1. 设置自启动后开机划词无反应。多处页面不弹浮条，尤其是 Codex 会话记录，同一窗口输入栏能触发。 | `3069291` [鼠标监听](../apps/host/src/tools/gesture.rs)独立等待系统消息，启用偏好与监听状态分开。启动失败最多重试两次，解锁、唤醒、资源管理器重启后按原偏好恢复。最后仍失败会在托盘和划词设置中提示。`8f3f674`、`014c204`、`8a067bd` [浮条取词](../tools/paste-lab/src/bin/selection-toolbar/uia.rs)结合手势起止点、焦点、命中元素、文本容器和父级查找选区，点击时复核原选文和位置。 |
| 2. 文档识别窗口不能拖动。 | `303cb77` 主窗、剪贴板、文档识别、二维码识别、智能拆图统一使用[标题栏拖动区](../apps/ui/src/window_frame.rs)。后续自绘标题栏配套使用 `custom_titlebar` 和 `title_region`，交互控件单独处理命中。 |
| 3. 托盘菜单太杂，要求去掉快捷键项。 | `6be74fd` 去掉截图、划词、剪贴板快捷键开关和注册状态，保留主窗快捷键录入、已绑定热键、自动划词开关及退出穿透操作。 |
| 4. 截图遮罩偶尔漏掉右下角，另一次只覆盖左上角。 | `a0408ec` [遮罩首帧](../apps/host/src/surface/mask.rs)对齐目标显示器的物理原点和客户区，先绘制整幅画面。遇到空白、局部或复杂裁剪区时整窗同步重绘。框选和标注仍按局部刷新。 |
| 5. 窗口拖边时抖动减轻但仍明显。 | `d250e98` 七个 GPUI 窗口在绘制前合并最新尺寸，避免沿用旧画面。主窗、文档、剪贴板在宽窄布局切换处留出 12 个逻辑像素缓冲。`2e331ad` 截图图库拖动中保持列数，松手重排并保留行内滚动位置。 |
| 6. 开启「截图时隐藏主界面」仍能截到主窗口。 | `c008956` [隐藏主窗](../apps/host/src/home.rs)按实际窗口句柄和进程识别，关闭隐藏过渡并等待桌面合成。框选、延迟、全屏和长截图在取图前隐藏主窗，框选转长截图保持隐藏，结束或取消后恢复。`4914d48` 从主窗点击「当前焦点窗口」时先隐藏，再锁定外部前台应用。托盘和快捷键保留原目标，不自动改截其他窗口。`c093119` 本轮补上重新框选、全选和方向键微调时的隐藏状态，避免操作中途提前恢复主窗。 |

开机未触发和偶发遮罩缺块的具体现场原因尚未确认。自动划词仍要求来源提供可靠的选区位置和明确的非密码属性。未开启剪贴板兼容模式时不尝试复制取文。`1733023` 修复移除托盘快捷键菜单后的返回码编译错误。0.8.0 已同步更新宿主、界面和浮条程序，随包说明改为从「快捷功能 → 快捷键」设置按键。

## 0.8.0 同包交付的目录备份与快捷功能

### 系统与数据

- `a2598bd`、`a692962`、`cb92459`　[本地备份与恢复](../apps/ui/src/home/system/backups.rs)接入 Ctrl+K 和[目录备份](../apps/host/src/settings/data/backup.rs)。参照原版 `config/routes/settings.js` 和 `main/services/data-root-backup.js`。默认勾选截图历史、剪贴板历史、设置，划词对话可选。勾选项只控制创建。目标目录下新建带时间的子目录，完成后回填来源目录。选择来源后自动预览，按模块列出数量和大小，展示版本、格式与清单摘要。诊断 ZIP 仍只含摘要。
- 这里说明 Native 目录备份。目录中的清单和偏好由当前 Windows 账户的 DPAPI 保护。设置排除供应商、密钥、自启动、目录路径和保存划词对话的授权。剪贴板只带索引引用的原件，复制文件只存路径。**截图、缩略图、标签和识字文字未加密。** 默认备份当前截图历史库，也可指定有 Native 标记的外部历史库。只读该库管理的文件，跳过用户另存的图片。单次上限 24,000 个数据文件、12 MiB 清单，按 64 KiB 分块复制和计算 SHA-256。
- `7f1ea4e`、`43d2621`、`ecb4208`、`059cea4`　创建和预览可取消，关闭主窗时请求取消并等待清理。恢复前重新核对清单和文件，确认后选择独立空目录。宿主停写后按确认的清单边复制边校验，保留修改时间，最后在同一注册表事务内切换设置和数据目录。非空模块替代对应历史，缺失或空模块沿用现有数据。仅恢复设置时不切换目录。恢复截图历史后使用新数据目录下的默认库，旧目录和外部库保留。恢复对话需要已启用「保存对话到本地」。迁移和恢复失败时尝试撤回本次新建的文件，强制退出或文件占用可能留下部分文件。重启后回到「系统与数据」显示处理结果。

### 快捷功能、截图、划词和剪贴板

- `cb94a55`　「其它 → 显示/隐藏所有贴图」只恢复此前批量隐藏的窗口，不激活贴图，保留各自的手动穿透状态。重新标注和收录过程中暂存的原图不参与。
- `ecdede7`、`81f47c7`、`fb73a53`　「其它 → 全屏画布」按光标所在显示器打开全选白底画布，复用标注、贴图、复制和导出。打开时不读取桌面，不合成光标。画布不支持实时贴图。历史来源新增 `canvas`，回退到 0.7.0 时旧程序无法显示这类记录。两项快捷功能均支持搜索和快捷键录入，默认未绑定。
- `21c80b2`、`928059b`　继续处理用户在 0.5.1 报告的标注闪烁。文字和序号按行刷新，拖动结束、微调、重新标注、改属性和撤销重做按受影响对象和控件刷新。保留遮挡与放大镜的联动。工具栏补按下、移出和松开反馈。水印、成品样式、状态提示或布局切换等仍可能整窗重绘。
- `20d4af5`、`f5ef0ef`、`f5d7815`　划词结果跟随主题、主色与圆角。重新生成时保留下一问及撤销记录。隐藏有草稿的窗口不按空闲超时回收，仍占用最多三个窗口中的一个名额，关闭或退出后草稿不落盘。流式回复复用已完成段落和代码块的解析及测量。
- `8162f3c`、`f047308`、`0f8c0a3`、`099a90b`　剪贴板容量紧张时可「仅看置顶」。Ctrl+J 在异步查找和重复收录后按记录定位，目标被筛掉时不误选其他记录。详情及已显示的识字结果高亮首处命中。超长文本和路径围绕命中截取最多 64 KiB，整条复制、粘贴仍用原件。单行摘要处理空白，缩略图失败仍可预览原图。

## 按任务找代码

| 任务 | Native 起点 | 接手时要注意 |
|---|---|---|
| 截图标注和悬停闪烁 | [鼠标消息和绘制](../apps/host/src/surface.rs) · [刷新范围](../apps/host/src/surface/editor/damage.rs) · [分块缓冲](../apps/host/src/surface/editor/patch.rs) · [工具栏](../apps/host/src/surface/editor/toolbar.rs) | 0.7.0 已处理框选和普通笔迹。文字、序号等后续修改随 0.8.0 交付。 |
| 贴图和截图翻译 | [贴图](../apps/host/src/surface/pin.rs) · [缩放](../apps/host/src/surface/zoom.rs) · [翻译](../apps/host/src/surface/ocr/translate.rs) · [译文排版](../apps/host/src/surface/ocr/overlay/flow.rs) | 装饰不改变图片位置及输出像素。译文放不下时仍可通过「全文」或「…」查看。 |
| 主窗与快捷键 | [分组](../apps/ui/src/home/chrome.rs) · [搜索](../apps/ui/src/home/search.rs) · [命令表](../apps/host/src/home.rs) · [热键](../apps/host/src/tools/keys.rs) | 0.8.0 为 23 项命令，0.7.0 为 20 项。新增动作要接通命令、执行入口、快捷键及搜索。 |
| 划词 | [工具设置](../apps/ui/src/home/toolbar.rs) · [浮条](../tools/paste-lab/src/bin/selection-toolbar.rs) · [结果窗](../apps/ui/src/answer.rs) | 原版参照 `config/routes/selection-toolbar.js`。保留选文、原窗口焦点和追问草稿。 |
| 剪贴板 | [设置](../apps/ui/src/home/history.rs) · [搜索](../apps/ui/src/clipboard/search.rs) · [导航](../apps/ui/src/clipboard/navigation.rs) · [详情](../apps/ui/src/clipboard/sheet.rs) | 原版参照 `config/routes/clipboard.js`。搜索结果返回时只恢复选中，不自动粘贴。 |
| 用量 | [宿主模块](../apps/host/src/usage/mod.rs) · [状态和授权](../apps/ui/src/home/usage.rs) · [仪表盘](../apps/ui/src/home/usage/view.rs) · [格式化](../apps/ui/src/home/usage/format.rs) | 原版参照 `main/services/usage-*.js`、`config/routes/usage.js`。默认关闭，文件级增量缓存，24 个月 UTC 半小时桶；见[用量页接入记录](#usage-delivery)。 |

## 开发约定

- 新会话收到继续开发指令后，按开头的优先级直接开发。只读相关代码即可，不再做阶段评估、测试计划、选型比较或人力排期。阶段 A 留作历史记录，未通过的项目照实保留，不阻塞产品开发。
- **资源有限，不运行测试。** 不写或运行自动化用例、回归、探针、基准、压测、长测、故障注入或模拟点击。不执行历史检查命令，不通过后台任务或其他代理绕过。原来的“每项最多五分钟”“每项都要做最小验证”已撤销。不要重复构建、打包或安装。
- 以用户实际安装和操作反馈判断体验。未实机确认时分别写明代码是否已入包，以及哪些现象仍待用户确认。没有用户明确要求，不自行启动应用、抢焦点、操作系统剪贴板、访问其他应用选文或打开录屏设备。
- 原版以 `F:\workspace\Highlighter` 当前工作区为只读参照。先看对应动作和状态如何变化，别只对照按钮名称。不得修改原版目录、安装、用户数据、自启动和快捷键。不要启动原版做对照。使用独立目录，按功能本地提交，不推送。

## 最近交付和安装说明

以下按各版本交付时的范围保留记录。旧版的 12 项统计包含当时列入计划的设备电量页，后续开发按[当前范围](#新会话从这里接手)执行。

- [0.9.3 安装包](../dist/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · **2026-12-18 23:00** · 未签名，**34,613,623 字节**，SHA-256 `911a4860d8bec1cf2c05eef549280e29d22f92132954b9c44f2fcf1b98ad7acb`。
- 源码 `54b5627`（代码 `ff5f01b`），包含上节[本地搜索窗口外观改动](progress.md#local-search-appearance)：移除输入框右侧关闭叉，底部排序改为当前字段名加上、下双箭头并按方向高亮，点击仍打开原有八种排序菜单；并保留 `d1efd20` 的本地搜索面板渲染闪退修复。锁定依赖离线 Release 重新编译 `highlighter-native`，其余四个载荷程序由 Cargo 判定为最新沿用；`tools/setup/build.ps1 -VerifyPayload` 核对 **16 项载荷哈希** 通过，第三方声明含 **294 个 crate、213 份去重文本**；ProductVersion 0.9.3 / FileVersion 0.9.3.0，成品摘要与校验文件一致。未运行测试/CI、未安装或启动应用、未推送。安装前请从托盘退出旧 Native，安装时仍可手动选择目录。

- [0.9.3 归档安装包](../dist/history/0.9.3-d1efd20/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/history/0.9.3-d1efd20/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · **2026-12-18 22:36** · 未签名，**34,605,885 字节**，SHA-256 `982679025bb70d6be29110d60d04c737cb021d702b934fb6806de2d7a88a7e59`。
- 源码 `d1efd20`（文档 `8966948`），包含[独立本地搜索面板有结果时闪退修复](local-search-crash-handoff.md)：同步 `render_row` 直接借用当前 `&Search`，弱引用仅供后续事件回调。锁定依赖离线 Release 构建主窗、宿主、划词工具栏、电量读取器与独立 OCR；`tools/setup/build.ps1 -VerifyPayload` 核对 **16 项载荷哈希** 通过，第三方声明含 **294 个 crate、213 份去重文本**；ProductVersion 0.9.3 / FileVersion 0.9.3.0，成品摘要与校验文件一致。未运行测试/CI、未安装或启动应用、未推送。安装前请从托盘退出旧 Native，安装时仍可手动选择目录。

- [0.9.3 归档安装包](../dist/history/0.9.3-1c3310a/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/history/0.9.3-1c3310a/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · **2026-12-18 22:15** · 未签名，**34,617,743 字节**，SHA-256 `42da59c2dc00b85a5821efd8086f9ccc44ffb76f0e0cff975afacf2752036d18`。
- 源码 `1c3310a`，包含[菜单、搜索、样式与动效改造](progress.md#navigation-followup)。锁定依赖离线完成宿主、主窗、划词工具栏、电量读取器与独立 OCR 的 Release 构建。第三方声明含 294 个 crate、213 份去重文本。`tools/setup/build.ps1 -VerifyPayload` 核对 16 项文件哈希，成品摘要与校验文件一致。安装前请从托盘退出旧 Native，安装时仍可手动选择目录。

- [0.9.3 归档安装包](../dist/history/0.9.3-3c6f707/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/history/0.9.3-3c6f707/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · **2026-12-18 19:55** · 未签名，**34,490,000 字节**，SHA-256 `e171b4a05aca0907b4daa5cf39f0a609d5bcf0e514f915c8c3045519280e6085`。
- 源码 `3c6f707`，包含读取器修复 `5c248dc`。锁定依赖离线构建，随包附带修复后的读取器和对应源码。第三方声明含 294 个 crate、213 份去重文本。通过 `tools/setup/build.ps1 -VerifyPayload` 核对 16 项文件哈希，成品摘要与校验文件一致。副屏验证使用本次 Release 产物，未执行安装程序。用户安装前从托盘退出旧 Native，仍可手动选择目录。

- [0.9.3 归档安装包](../dist/history/0.9.3-98745ff/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/history/0.9.3-98745ff/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · **2026-12-18 17:31** · 未签名，**34,483,280 字节**，SHA-256 `a9fbd33dea9dffbc69b8aa0fc62d0c61b3632b15c4fb1318a4178df6221aeb88`。
- 源码 `98745ff`，锁定依赖离线构建宿主、主窗、划词工具栏、外设电量读取器和独立 OCR。随包附带 `highlighter-battery.exe` 和 `battery-source.zip`。第三方声明含 294 个 crate、213 份去重文本。通过 `tools/setup/build.ps1 -VerifyPayload` 核对全部 16 项文件哈希，成品 SHA-256 与校验文件一致。未运行测试、CI、应用或安装程序，未推送。安装前请从托盘退出旧 Native，安装时可手动选择目录。

- [0.9.3 归档安装包](../dist/history/0.9.3-7bac605/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/history/0.9.3-7bac605/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · **2026-12-18 16:17** · 未签名，**32,884,813 字节**，SHA-256 `c9bba04ed8acf9129db6ce4cf08a39688856e0bca9066ded1cd8d97120d078f2`。
- 程序源码 `7bac605`，含[外设电量圆环卡片](progress.md#peripheral-battery)。按锁文件离线构建，独立 OCR 沿用 Cargo 判定为最新的产物。第三方声明共 284 个 crate、211 份文本。7-Zip 解包核对全部 14 项文件哈希，成品摘要与校验文件一致。未运行测试、CI、应用或安装程序，未推送。
- 制包前本机同名文件的哈希与 2026-12-17 23:38 的 `a030578` 记录一致，旧包和校验文件已移存 [dist/history/0.9.3-a030578/](../dist/history/0.9.3-a030578/Highlighter-Native-Setup-0.9.3-x64.exe)。安装前请从托盘退出旧 Native，安装时仍可手动选择目录。

- [0.9.3 安装包](../dist/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · **2026-12-18 12:46** · 未签名。**32,646,110 字节**，SHA-256 `a4cddb3c2ee1ceb98e6ad7efd5fb296dad30ecc4aaec6887b367b54715a3901c`。
- 本次在 `82a8ca9`（程序源码与更新后的随包说明；打包脚本另含修复 `8b37eb2`）上按锁文件离线 Release 编译主窗、宿主、划词工具栏和独立 OCR 进程，再用 `tools/setup/build.ps1 -VerifyPayload` 制包。包含截至 `82a8ca9` 的 P0–P2 全部源码：截图工具栏区域录制、本地搜索、录屏（窗口/麦克风混音/快捷键/异常恢复/剪辑导出/标注/鼠标高亮/空闲建议/分轨音频）、OCR 阅读顺序与表格、文档公式与长截图编辑、用量增量与页面备份、原版 ZIP 截图导入、多语言收尾、更新渠道与许可。解包核对 14 项文件哈希，安装包摘要与校验文件一致；ProductVersion 0.9.3。第三方声明 284 个 crate、211 份文本（含 geo-types 0.7.19 与 seahash 4.1.0 独立许可）。未运行测试、CI、应用或安装程序，未推送；FFmpeg/Everything 未内置，发布源与签名证书未落实。
- 制包前本机 `dist/` 的 08:55 版 0.9.3 包（32,134,143 字节、摘要 `bdc03fed…`）已原样移存 [dist/history/0.9.3-183a2c6/](../dist/history/0.9.3-183a2c6/Highlighter-Native-Setup-0.9.3-x64.exe)。
- [0.9.3 安装包](../dist/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · **2026-12-18 08:55** · 未签名。**32,134,143 字节**，SHA-256 `bdc03fedce894feda612c7640bd1c321e0fcb5993b850cc315039810847d5208`。
- 本次在 `183a2c6`（程序源码仍为 `186f027`）上按锁文件离线 Release 编译主窗、宿主、划词工具栏和独立 OCR 进程，再用 `tools/setup/build.ps1 -VerifyPayload` 制包。包含[截图工具栏区域录制](#region-recording-delivery)、本地搜索、录屏工作台/控制条/暂停/系统声音、[悬浮筛选与趋势改版](#usage-chart-update)及[四项实机反馈修复](#feedback-093)。解包核对 14 项文件哈希，安装包摘要与校验文件一致；ProductVersion 0.9.3。第三方声明 284 个 crate、210 份文本，geo-types 0.7.19 和 seahash 4.1.0 仍缺独立许可文件。未运行测试、CI、应用或安装程序，未推送。
- 制包前本机 `dist/` 的 0.9.3 包为 19:00 的 `218b0c1` 版本（31,772,243 字节、摘要 `d7a1ab5d…`），已原样移存 [dist/history/0.9.3-218b0c1/](../dist/history/0.9.3-218b0c1/Highlighter-Native-Setup-0.9.3-x64.exe)。本机未找到交接文档记载的 20:01 `51dd551` 与 23:38 的 0.9.3 包文件，旧记录保留原文。
- [0.9.3 安装包](../dist/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · **2026-12-17 23:38** · 未签名。**32,126,303 字节**，SHA-256 `1cd39c52a4df72f6dbcc43aab2f8b27cca468f0d9fe6ac8494751114d487c9d2`。
- 本次在 `a030578`（程序源码 `186f027`）上按锁文件离线 Release 编译主窗、宿主、划词工具栏和独立 OCR 进程。包含[截图工具栏区域录制](#region-recording-delivery)、本地搜索、录屏工作台/控制条/暂停/系统声音、[悬浮筛选与趋势改版](#usage-chart-update)及[四项实机反馈修复](#feedback-093)。`tools/setup/build.ps1 -VerifyPayload` 解包核对 14 项文件哈希，安装包摘要与校验文件一致；ProductVersion 0.9.3。第三方声明 284 个 crate、210 份文本，geo-types 0.7.19 和 seahash 4.1.0 仍缺独立许可文件。未运行测试、CI、应用或安装程序，未推送。
- 20:01 的 `51dd551` 包（31,846,807 字节、摘要 `a5f64d6a3ecb26e7596d62d5177acc090ee6de0aa8da8bb12ec381dea8cf29ae`）已原样移存 [dist/history/0.9.3-51dd551/](../dist/history/0.9.3-51dd551/Highlighter-Native-Setup-0.9.3-x64.exe)。
- 此前 20:01 的 [0.9.3 安装包](../dist/history/0.9.3-51dd551/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/history/0.9.3-51dd551/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · **2026-12-17 20:01** · 未签名。**31,846,807 字节**，SHA-256 `a5f64d6a3ecb26e7596d62d5177acc090ee6de0aa8da8bb12ec381dea8cf29ae`。
- 此前 20:01 在 `51dd551` 上按锁文件编译主窗、宿主、划词工具栏和独立 OCR 进程。包含[悬浮筛选与趋势改版](#usage-chart-update)、[四项实机反馈修复](#feedback-093)及更新后的使用说明。`tools/setup/build.ps1 -VerifyPayload` 解包核对 14 项文件哈希，安装包摘要与校验文件一致。第三方声明含 284 个 crate、210 份文本，geo-types 0.7.19 和 seahash 4.1.0 仍缺独立许可文件。未运行测试、CI、应用或安装程序。
- 19:00 的 `218b0c1` 包（31,772,243 字节、摘要 `d7a1ab5dd1a8b2611f9846fc6841166bef368d0421873c635642333f0af576be`）为此前构建，详见[四项实机反馈](#feedback-093)。2026-12-18 制包前本机 `dist/` 中存放的是此版本，已移存 `dist/history/0.9.3-218b0c1/`。
- 17:14 的 `34f715d` 包（31,768,543 字节、摘要 `dda1db8b220910c324a57f96a628126bf0dd74f523dbf65692f35585b37ceece`，含[用量页接入](#usage-delivery)和更新后的使用说明）已原样移存 [dist/history/0.9.3-34f715d/](../dist/history/0.9.3-34f715d/Highlighter-Native-Setup-0.9.3-x64.exe)。
- 首次交付的 0.9.3 包由 `41fc412` 生成（29,575,751 字节、摘要 `79318405f6240794b6bf0f5e358d20708f58a126ee0c9b254bcf5fb785c13569`、274 个 crate/199 份文本、源码基线 `3a7be9e`），已原样移存 [dist/history/0.9.3-41fc412/](../dist/history/0.9.3-41fc412/Highlighter-Native-Setup-0.9.3-x64.exe)。
- 六个 OCR 输入均有校验：四个二进制与 [resources.json](../apps/ocr/resources.json) 的长度、SHA-256 一致；两份许可文本取自 microsoft/onnxruntime `v1.27.0`。
- [0.9.2 安装包](../dist/Highlighter-Native-Setup-0.9.2-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.9.2-x64.exe.sha256) · 7,842,017 字节 · 未签名。摘要为 `d6f460a663e83875b379439331854e93c8cdf82ce51c44ce3104d64bf4766742`。
- 0.9.2 程序和随包说明截至 `d82f678`。三个 Release 入口离线编译，制包时核对 7 个包内文件，安装包摘要与校验文件一致。第三方声明覆盖 222 个依赖，seahash 4.1.0 仍缺独立许可文件。未测试、运行 CI、启动、安装或推送。

- [0.9.1 安装包](../dist/Highlighter-Native-Setup-0.9.1-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.9.1-x64.exe.sha256) · 7,816,138 字节 · 未签名。摘要为 `41f70419b4304ba8098ce4fdb45658ac1cdbb09f62f5e2b7b640ad87bf20d4b8`。
- 0.9.1 程序和说明截至 `f3d8a2c`，已包含前一轮样式调整和本轮五项实机反馈的处理。三个 Release 入口离线编译，NSIS 制包时核对 7 个包内文件的哈希，安装包摘要与校验文件一致。第三方声明覆盖 222 个依赖，seahash 4.1.0 仍缺独立许可文件。未测试、运行 CI、启动、安装或推送。

- [0.9.0 安装包](../dist/Highlighter-Native-Setup-0.9.0-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.9.0-x64.exe.sha256) · 7,757,277 字节 · 未签名。摘要为 `8901b7d901df8c3aa4a591d6151aaeb3d488a1bb9b4357c968ca6b44bb917d0a`。
- 0.9.0 程序和说明截至 `1301e4b`。按用户允许的重要节点制包。三个 Release 入口已离线编译，修正批量导出后增量编译并用 NSIS 制包。包内 7 个文件哈希匹配，安装包摘要与校验文件一致。第三方声明覆盖 222 个依赖，seahash 4.1.0 仍缺独立许可文件。未运行测试、CI、应用或安装程序，未安装、未推送。

- [0.8.0 安装包](../dist/Highlighter-Native-Setup-0.8.0-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.8.0-x64.exe.sha256) · 7,678,019 字节 · 未签名。摘要为 `061cb61a6c21e7df93ec5a49c86a2caab4a7d2710cdfe857f10ea2a628cb5099`。
- 0.8.0 程序和随包说明截至 `75ed168`。本轮用户允许有限检查和重要节点制包。已离线编译三个 Release 入口并用 NSIS 制包，解压后的 7 个文件逐一核对哈希，安装包摘要与校验文件一致。收集 222 个依赖的第三方声明，seahash 4.1.0 仍缺独立许可文件。未启动应用、运行安装包或做功能测试。
- 2026-12-17 11:35 在当前工作区按 `41f04d9` 的同一源码重新编译并制包，得到 7,678,019 字节、摘要 `061cb61a6c21e7df93ec5a49c86a2caab4a7d2710cdfe857f10ea2a628cb5099` 的安装包。此次构建与 10:40 的初次构建（7,679,292 字节，`0c88ebeee5e61d1c0a8e9234807b415c008d14ba6ab33d104d70a078aa5e2a6b`）不逐字节一致；当前 `dist` 以新摘要及校验文件为准。
- [0.7.0 安装包](../dist/Highlighter-Native-Setup-0.7.0-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.7.0-x64.exe.sha256) · 7,119,739 字节 · 未签名。摘要为 4a650f1fae4b72893aae6a1e40a8462fef9a2706030d5b3b8d43d3d5b00d41cd。
- 0.7.0 交付源码截至 19d11c2，随包说明截至 9dc4b1f。已离线集中编译 highlighter-host、highlighter-native、selection-toolbar 三个 Release 入口，使用 NSIS 制包。收集 222 个依赖的第三方声明，seahash 4.1.0 缺少独立许可文件。未运行测试、程序或安装包，未调用模型，未推送。
- **截图历史按原版默认开启，保留 200 张，图片和缩略图未加密。** 可在「截图与录制」关闭「记录截图历史」，或在普通截图时选择「本次不存历史」。长截图只受全局开关控制。剪贴板图片历史超过 64 MiB 后回退到 0.4.0 可能无法加载。
- 安装前从托盘退出旧 Native。保留手动输入或浏览选择安装目录、普通启动打开主窗和独立用户数据。首次使用需在设置页启用自动划词和剪贴板历史。快捷键默认关闭。见[随包使用说明](tools-guide.txt)。
- 安装包在本机工作区的 `dist/` 下，保留旧版和手动选择安装目录。用户自行安装。
- 当前随包说明对应 0.9.3。历史安装包保留各自版本的说明。

### 旧版安装包与回退注意事项

- [0.6.0 安装包](../dist/Highlighter-Native-Setup-0.6.0-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.6.0-x64.exe.sha256) · 7,036,627 字节 · 未签名。摘要为 a40d3073cecdee096fc2b568f166497a9b87974462ba1f0010299295b6ecccf2。
- 0.6.0 程序源码截至 99521ef，随包说明截至 6e0fe7f。只对 highlighter-host、highlighter-native、selection-toolbar 三个正式入口集中做了离线 Release 编译和 NSIS 制包。未测试、未启动、未安装、未调用模型、未推送。制包收集了 222 个依赖的第三方声明，seahash 4.1.0 缺少独立许可文件。
- **回退提醒**　剪贴板文本和路径累计超过 1 MiB 时，0.5.1 可能无法读取历史。截图历史中手动识别生成的文字索引和图片均未加密。自定义截图历史目录独立于软件数据目录，切换不搬移已有记录。
- [0.5.1 安装包](../dist/Highlighter-Native-Setup-0.5.1-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.5.1-x64.exe.sha256) · 6,817,031 字节 · 未签名。摘要为 96cd8e46f574001d6bc0433655ffa1d0cdde5808e68e4d7b48114d1da59ecd03。
- 0.5.1 从 72e1219 交付源码集中完成 Release 编译和 NSIS 制包。三个正式入口为 highlighter-host.exe、highlighter-native.exe、selection-toolbar.exe。未跑测试、程序、联网模型调用或安装，未推送。制包时收集了 222 个依赖的第三方声明，seahash 4.1.0 缺少独立许可文件。分发产物仅保留在本地。

## 0.7.0 相对 0.6.0 的交付范围

以下改动已收入 0.7.0，含前一批 16 次源码提交。用户实机反馈见文首，尚未逐项验收。按交付时范围，一级导航接入 9/12 项。

- e48bd97、e68d982　[水印工具](../apps/host/src/surface/editor/watermark.rs)在截图工具栏下方展开，底部不够时放上方。提供文字、追加日期、透明度、颜色、间距、大小、角度和实时预览。添加后保存参数，取消放弃预览。使用原生编辑框和输入法。按旋转后的行列布局分块绘制，保留已应用的日期。兼容 0.6.0 的水印偏好。
- 8bff2f5　快捷功能分组、搜索和快捷键列表统一，保留页签、焦点以及现有 20 项命令。Ctrl+K 定位快捷键录入框，悬停显示冲突对象或暂停原因。
- 2ca932a　划词结果中宽表格和长代码支持 Shift+滚轮、横向滚动条、点击轨道翻页及边缘拖选。普通滚轮继续上下浏览对话。
- 3150e26、987de9f　剪贴板全文和识字结果可以双击按词、三击按行选择、反向拖选、在边缘滚动。图片加载和读取失败分开提示，失败时保留已有缩略图和元数据。表格另存取消恢复原提示，成功显示文件名。

- 8219d9a、c2ec085、9845cae　[截图设置](../apps/ui/src/home/capture.rs)按「截图与输出」「文本识别」「固定到屏幕」分栏，保留各栏滚动位置，Ctrl+K 可直接定位。只在打开文本识别栏且模块启用时读取本机 Windows OCR 语言列表。新截图识字默认显示结果，可选择复制全部文本或复制文本并关闭截图。剪贴板或前台变化、识别失败、复制失败时保留窗口。用户操作贴图后取消自动关闭。已有贴图、重新标注、局部补识别和截图翻译不触发该选项。
- 529523c、9cbdaf6、9845cae　成功另存 PNG 后记住目录，手动更改导出目录会替换上次位置。快速保存首次无目录时打开保存对话框。「复制后自动保存」默认关闭，开启并有目标目录后，框选、全屏和焦点窗口复制成功才另存 PNG。与历史共用已有写入队列，最多 2 个任务、累计 128 MiB。全局关闭历史仍可自动保存，选择「本次不存历史」或私密复制时两者均跳过。已有贴图和长截图复制不自动另存。
- 4e5a4f3、8ac9ae7　「截图带光标」默认关闭，框选和全屏成品按抓屏时的光标热点合成，识字、翻译、表格及二维码仍用无光标图片。「截图快门音」按原版默认开启，复用原版自制的 shutter.wav，首次显示交互截图窗口时异步播放一次。
- d5ab2d8、bb82dd6、165a716、f6afcd2　新贴图按 5%、10%、15%、20%、25%、50% 六档滚轮步进缩放，默认 10%。包含截图窗口直接转成的贴图。保留鼠标锚点、Ctrl+0 复位、Ctrl+滚轮调透明度及单张手动穿透。
- 28c201f　在 0.6.0 的标注移动局部重绘之上，框选时也先合成遮罩、原图及放大镜，再显示到屏幕。常规标注落笔和抬笔按笔迹与受影响控件刷新。文字、序号、重新编辑和部分状态切换仍会请求完整缓冲重绘。
- 814d403、318f41b　划词追问输入支持 32 步撤销和重做、Ctrl+Insert、Shift+Insert、Shift+Delete、Ctrl+Shift+V，长粘贴保留光标后的文字。结果支持双击按词、三击按段连续拖选复制或引用。
- 88e71ad、1443777　剪贴板面板在搜索期间接收向下导航意图，结果返回后定位，避免自动粘贴。筛选后仍有同一条记录时保留详情，复用进行中的查询。识字视图处理 Home、End、Page Up 和 Page Down。

## 0.6.0 相对 0.5.1 的交付范围

用户要求优先接入设置页。按当时的 12 项范围，**0.6.0 安装包接入 9 项，0.5.1 安装包为 7 项。** 新增「通用」「系统与数据」。入口数量不代表各页功能已齐全。

- 362eccd、f7524d4、4e2b76d　[通用](../apps/ui/src/home/general.rs)接入主窗深浅色、主色、圆角、紧凑布局、启动与托盘、游戏模式、运行日志和模块开关，支持 Ctrl+K 搜索定位。Native 自启动默认关闭，由用户自行开启，登录时进托盘，关闭托盘时打开主窗。日志默认关闭，本地上限 256 KiB。
- 166c682、0b7ee6e　OCR、翻译和 AI 开关接入截图和历史识字、划词翻译与解释、追问、视觉模型、剪贴板识字等入口。
- f7524d4、a629c54、649d20e　[系统与数据](../apps/ui/src/home/system.rs)可打开数据目录、确认后迁移到本地空目录并重启、预览和导出本地诊断 ZIP、清空截图历史或重置设置。迁移保留旧目录，复制失败时新目录可能有部分文件。重置会清除 Native 的 API 密钥、快捷键及自启动等配置，保留数据目录和历史。诊断包只含说明和摘要，不含截图、提示词或日志正文。
- 39c29e6、0d96b8c、1d31446、7d7b919　截图设置接入导出目录、遮罩颜色与透明度、主色和双击复制。导出目录用于快速保存、打开图片目录和 PNG 另存为初始位置，清空后恢复默认。

- 64cda2d、32b424e　对照原版重排划词工具和剪贴板历史设置。划词工具按组显示，搜索引擎随保存和排序提交，提示词窄窗换行。剪贴板保留录制快捷键和清空确认，补数值步进、容量预览滑块键盘操作和清空期间的重复点击保护。
- a3e2f12、6af1430　截图历史存储目录支持手填和浏览，切回旧目录可继续查看。自定义目录使用独立标识和专用文件名前缀，与截图导出目录分开，管理历史只处理该目录中 Native 创建的对应记录。
- d5b8fa0、f9adfb5、82d1382　「截图与输出」改为原版分组，新增截图命名模板、序号跨截图保留、水印文字、不透明度及附加日期。选水印工具时预览，回车应用并保存默认值，Esc 取消。手动应用后的日期固定，撤销或导出时不再变动。快速保存使用东八区时间戳，模板后缀支持 {app}、{date}、{time}、{datetime}。仅影响导出文件名，保留历史索引格式。

| 0.5.1 用户实测 | 0.6.0 已交付修改，效果均待确认 |
|---|---|
| 截图工具栏图标有锯齿 | 294bcee　按显示器 DPI 和目标尺寸多倍采样后缩小绘制，去掉固定小位图放大。 |
| 鼠标划过工具栏时闪烁 | 2c19d95　仅重绘受影响的按钮和浮层，复用局部缓冲区合成后一次显示。大区域由 4b122bf 改为分块合成。 |
| 贴图静止时难以辨认边界 | 90297ec、1d31446　对照原版加入圆角、四边明暗描边和内阴影，向 Windows 请求外阴影。外阴影受系统合成和窗口模式影响。装饰只用于显示，保留贴图位置、尺寸、导出像素和手动穿透操作。 |
| 截图翻译质量差、排版混乱、小区域译文被截断 | 223c4c4、72b3568、435304f　按段落合并跨行原文，结合上下文和目标语种分批翻译，遇到模型截断时缩小批次重译。按实际字宽折行、调整字号并利用邻近空白。仍放不下时保留原图，从「全文」「…」或菜单「查看完整译文」定位完整段落。失败保留原文和位置。识别与译文质量仍受 OCR 和模型影响。 |
| 使用截图工具标注时屏幕不断闪烁 | c75c24c、4b122bf、83e515c、7a0c415　0.5.1 的标注拖动会反复请求整窗重绘，早先的悬停缓冲也会在标注时跳过。现按前后笔迹和图形范围局部重绘，取色只更新提示位置。底图、遮罩、标注和工具条在同一缓冲区合成，超过 1024 × 1024 像素容量时分块复用。按下、松开和切换工具仍可触发整窗更新，同样使用缓冲。 |

0.6.0 已完成交付编译和打包，未安装、启动或测试。用户没有逐项确认 0.4.0 反馈的 9 项修复效果，仍保留待确认状态。

### 0.6.0 同时交付的搜索、快捷功能与历史改进

- f46d7ba、41d7d1f　已撤下独立 AI 对话、独立翻译的导航、专用快捷命令、输入改动和请求代码。这两页从未包含在 0.5.1 中。
- 677e85c　主窗 Ctrl+K 搜索结果支持点击或回车定位快捷功能、划词、剪贴板和截图设置。按当前布局定位目标行并高亮 1.8 秒，提示词和容量等输入可直接编辑，清空记录等操作只定位。截图历史增加按 PDF 和图中文字识别查找入口，目前跳到历史页面。
- c21abb9、3d83c67、41d7d1f、b30981c　快捷功能「其它」补解释剪贴板文本、固定本地图片、打开图片目录、打开截图历史和取消全部穿透。沿用原有划词结果窗口，解释操作只读本次指定的文本，最多 10000 个 UTF-16 单元，排除带隐私标记或内容已变更的剪贴板。原快捷键绑定保留，新动作默认不绑键。
- 7daa07c、e96d546　剪贴板持久化文本和路径改用当前账户 DPAPI 加密摘要，输入停顿 120 毫秒后后台检索，按需解密候选原件，收录识别文字时核对重复项。保留 V1 索引与原件，摘要可重建。累计文本和路径超过 1 MiB 后，回退到 0.5.1 可能无法读取历史。
- ccf37a2、b6d69dd　截图历史支持手动本地识别、补齐和检索图中文字，以及按列表顺序导出最多 50 页 A4 PDF。**手动识别后，文字索引随对应截图以明文存于选定的历史目录**，删除和轮替同步清理。未自动扫描整个图库。

## 0.5.1 相对 0.5.0 的交付范围

**用户实机反馈来自 0.4.0 安装包。** 本版以 0.5.0 源码为基础。以下按受影响窗口及行为拆成 9 项，均已做源码修改。没有自行运行或测试，9 项实际效果均待用户确认，尤其是缩放流畅度和混合 DPI 多屏恢复。

| 0.4.0 用户实测 | 0.5.1 已实现和交付 |
|---|---|
| 主窗、剪贴板无法用鼠标拖动（2 项） | fb1f8ac、c564b9a　GPUI 0.3 在 Windows 没有实现原来调用的 start_window_move。改用 WindowControlArea::Drag 由系统处理标题栏拖动。主窗可拖标题栏或品牌区，剪贴板可拖标题区，暂停和关闭按钮保持可点。二维码和拆图同处修正。 |
| 主窗、划词结果窗、剪贴板拖边卡顿（3 项） | 23aee54　[窗口缩放](../apps/ui/src/window_frame.rs)让 Windows 直接调整外框，仅在交互缩放期间按显示器刷新间隔合并尺寸和位置通知，复用 GPUI 已有绘制与窗口消息循环，松手立即同步最终客户区。54802ab 主窗复用快捷键名称并暂停新缩略图读取。fce9c00 划词复用长文和追问折行，减少视口外绘制。70f4cd6 剪贴板复用网格和可见条目索引，拖边时暂缓新缩略图和长文本重排。 |
| 剪贴板默认过大，调整后重开不记尺寸（2 项） | c564b9a　[窗口尺寸](../apps/ui/src/clipboard/placement.rs)默认由 480 × 640 改为 404 × 500，最小 380 × 420 逻辑像素。手动调完后写当前账户 ClipboardPanelSize，重开按显示器工作区和 DPI 恢复。系统自动裁剪不覆盖用户选择。注册表不可写时只在当前进程记住。 |
| 截图没有遮罩，进入工具栏仍为截图圆圈（2 项） | ba7e80c、59f4be3　[截图遮罩](../apps/host/src/surface/mask.rs)按原版默认 46% 黑色遮暗，选区内保留原亮度。仅绘制到显示窗口，拖动时局部重绘边界与放大镜。工具栏按钮显示手形，间隙、浮层和不可用按钮显示箭头。避免控件触发画布操作。 |

### 0.5.1 安装包的入口统计

按当时的范围，原版 config/config.html 的 15 项一级导航扣除录屏、独立 AI 对话和独立翻译后有 12 项。0.5.1 已接入 7 项，分别是快捷功能、截图历史、划词工具、剪贴板历史、截图与录制中的截图设置、AI 与模型和关于。对照 config/routes/home.js 的 screenshot 组，首页 11 个截图动作都已接入。入口数只表示覆盖范围，详情和交互一致性仍有缺口，不能直接当成项目完成百分比。

## 0.5.0 相对 0.4.0 的交付范围

- [0.5.0 安装包](../dist/Highlighter-Native-Setup-0.5.0-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.5.0-x64.exe.sha256) · 6,802,841 字节 · 未签名。摘要为 0a18ce2f1e1c96ae1e006b716a6787d6e2ab84d5a6f12ba87c544c609daa8ed6。


本次交付包括 0.4.0 之后至 599a617 的 23 个功能提交和后续主界面、划词、剪贴板、截图历史与标注开发。原版工作区只读对照。以下为源码已实现并随包交付的内容，**用户实机待确认**。

### 主界面、划词、剪贴板与标注补齐

- 53f8584、fa6bab8　[主窗](../apps/ui/src/home.rs)接入原版分组、标题栏、识别引擎和模型与热键状态、快捷页签及窄窗说明。Ctrl+K 可匹配多个关键词，按标签和关键词位置排序，开始没有预选，上下键从首尾进入。只列有实现的页面和功能，尚无本地搜索索引状态。OCR 状态只显示引擎配置。
- 4314aa4、96deb6f　[追问输入](../apps/ui/src/input/composer.rs)按字形和可用宽度换行，最高 120 px。原文、思考和回答连续边缘拖选只在有效拖选期间请求下一帧，IME 候选、光标和跨段拖选待实机确认。
- 1ca518f、c9201e4　[剪贴板](../apps/ui/src/clipboard/grid.rs)打开不预选，搜索框 ↓ 从第一条开始，方向键按混排网格移动并居中。补搜索高亮、刷新提示、统计和置顶标识。Ctrl+Enter 失败时面板仍打开则显示状态栏，已隐藏则在原位置显示 4 秒非激活提示。目标恢复、多屏 DPI 和滚动定位待实机确认。
- 169a958、0894a0e　[工具栏](../apps/host/src/surface/editor/toolbar.rs)按工具记住参数，第二行可改粗细、空心或填充、虚线、矩形圆角、箭头两端、高亮浓度及文字粗体和字号。同步到选中对象、文字测量、撤销重做和出图。水印参数面板仍需继续对齐。

### 截图历史

- 7248970、be92eb0　[历史存储](../apps/host/src/surface/gallery.rs)按原版默认开启，最近 200 张，范围 10–1000。成品 PNG、缩略图和标签明文存放在 %LOCALAPPDATA%\Highlighter-Native\Captures-v1。与加密剪贴板历史分开。全局关闭保留已有记录。单次「本次不存历史」抑制当前记录，并在复制时请求 Windows 排除历史和同步，明确保存的文件照写。原版独立长截图会话仅受全局开关影响。
- 复制、保存、固定、截图识字贴图、全屏和焦点窗口等输出接入历史。仅保留合并后的图片。单图最多 33554432 像素，异步写入队列最多 2 张合计 128 MiB，超限时可能不记录。长图另存 PNG 仍逐行编码。图片编号和尺寸来自文件名，在历史页打开、刷新和恢复前台时读目录，按可见行读取缩略图。
- fa6bab8、b7d00e2　[截图历史](../apps/ui/src/home/shots.rs)每批 40 条，支持按来源、标签、文件名和日期搜索筛选，标签增删，预览缩放、复制、地址、勾选、批量 PNG 导出与删除。常规图在前台交给[历史编辑器](../apps/host/src/surface/reannotate.rs)，Ctrl+S 写入新记录，保持原图。长截图没有编辑入口。尚未实现同一文档多修订、恢复上次的标注对象、按图中文字检索和批量 PDF。

### 划词、剪贴板与模型

- 38126be、907aa36、dab02a8、91a1d19　[划词结果窗](../apps/ui/src/answer.rs)在追问得到接收回执后再清除草稿或替换旧回答，提示省略轮次。原文、思考和对话补细滚动条、键盘翻页、跨段拖选和复制，引用限定在单条回答。Tab、Shift+Tab、Enter 和空格支持工具按钮。追问自动折行及边缘滚动见上方 4314aa4、96deb6f。
- ac7b2ae　[剪贴板图片存取](../apps/ui/src/clipboard/history/archive/photos.rs)保留 V1 历史原件与索引格式，新增当前账户加密的 pictures.bin 和逐图 .thumb 缓存。列表按可见行请求缩略图，每批最多 4 张。复制、粘贴、预览、识字、贴图、表格和去重按需读取并校验原件。旧档或元信息失效时逐图回填。已持久化图片按配置容量淘汰，临时和待写入的图片仍受 64 MiB 限制。**图片历史超过 64 MiB 后回退到 0.4.0 可能无法加载。** 文本与路径尚未按需读入。
- 69c494e、dfc3624　[模型编辑](../apps/ui/src/home/models/editor.rs)新增「支持图像输入」，旧配置默认关闭。视觉供应商按原版取聊天分配，缺失时回退翻译。视觉请求会复核确认时的服务地址、协议和模型。只编码确认选区的像素，PNG 最大 15 MiB，单次响应最多 2 MiB。截图翻译仍只发文字。

### 截图、贴图和文档

- ad421b0、6c82133、99d9236　[截图工具栏](../apps/host/src/surface/editor/toolbar.rs)采用线性图标、圆角分组、悬停名称和按工具显示的第二行线宽选项。根据显示器缩放换行及上下定位，绘制和鼠标命中共用一次布局结果。图标为手工重画，64 个缓存槽，未实机确认与原版的视觉一致性。额外的收录、层级、删除和拆图动作保留在「更多」。
- 3671e5b、b937011、599a617　[逐段翻译](../apps/host/src/surface/ocr/translate.rs)显示进度，在完整段落返回后更新贴图，失败和放不下的段落按原坐标显示原文。点击编号、双击段落或选「查看完整译文」打开 [双语对照](../apps/ui/src/review.rs)。支持定位、复制原文或译文、复制双语、编辑、Ctrl+Enter 保存、Esc 取消、翻译此段和恢复手改译文。校正只保留在当前贴图，单段手改最多 24000 个 UTF-16 单元，最多同时打开 3 个窗口。完整失败时可右键「翻译」重试，切换原文与译文不重发。
- 9432a58、0e4115f、99d9236　截图工具栏和贴图菜单「文字标注」先贴图再识别。在原图上拖选、双击选词、三击选行，支持三色高亮、下划线、删除线、线宽、局部和全图清除，最多 100 步历史和 2000 段。复制或保存标注图只绘制已确认的标记。字符位置由行框和字形宽度估算，特殊字距可能偏移。[局部补识别](../apps/host/src/surface/ocr/scan.rs)只在本机裁图并追加非重复行，最多 500 行，保留已有标注索引，不触发云端重译。新增行使用追加顺序。实心遮挡最后绘制，识别不带普通标注及成品边框。
- 69504f2、ac9bc8f、94e52c3、75e7dc0　「图片转文档」按用户选择直接发送遮挡后的截图给已启用的视觉模型，生成 Markdown 或 HTML，保存或取消后保留截图，不自动打开文件。「[文档识别](../apps/ui/src/document.rs)」在单张源图上可追加、移除、恢复、重排最多 12 个选区，显示目标后确认识别，串行请求，可取消并单独重试。没有配置视觉模型时可本机 OCR 和本地编辑。支持源图联动、编辑块与公式、调整插图框、复制、保存 PNG 和导出 Markdown 及配图目录。配图来自选区像素，不访问模型给出的图片网址。复杂公式回退源码，导出暂用二级标题和独立公式。
- c3a0919、41f3389、00a9648、049cf11　[长图贴图](../apps/host/src/surface/long_view.rs)按拼接方向滚动、拖动滚动条、翻页、Ctrl+0 复位，复制和保存仍用整图。横向滚动沿用纵向交互。托盘「工具 → 固定图片到屏幕」可选 PNG、JPEG、WebP、BMP，按需解码，文件最大 128 MiB、总像素最多 33554432。焦点窗口截图失败或近黑时通过 Windows Graphics Capture 再取同一窗口一帧，限 1000 万像素，4 秒后不写剪贴板。卡住的 PrintWindow 调用本身无法强行中止。

## 0.4.0 相对 0.3.0 的交付范围

- [0.4.0 安装包](../dist/Highlighter-Native-Setup-0.4.0-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.4.0-x64.exe.sha256) · 5,852,909 字节 · 未签名。摘要为 f3923d20774345148eb8a7fad55216ba358c10262604bf381dd048e1ab98e36b。

本节包含 ada9032 之后至 24c096b 的改动。**已随 0.4.0 交付，尚未收到用户实机确认。** 没有启动原版或 Native，也没有调用模型。Release 编译保留一条实时贴图原子计数方法 fetch_update 的弃用警告。

### 首页、托盘和截图工具栏

- 1545634、0606b37　[首页](../apps/ui/src/home/capture.rs)增加延迟截图、截取全屏和当前焦点窗口，接入对应快捷键和托盘「更多截图方式」。首页延迟默认 3 秒，可输入 0 立即截图。全屏复制鼠标所在屏。焦点窗口使用 PrintWindow，目标不支持时可能失败或得到空画面，尚缺原版的备用捕获路径。
- 4cf2495、1816870、0e9f2eb　[二维码识别](../apps/host/src/surface/qr.rs)可从首页、截图工具栏和贴图右键进入。遮挡与马赛克保留，本机解码，结果窗可选择和复制文字，仅点击打开链接时交给浏览器处理 HTTP 或 HTTPS。贴图菜单补回「拆图…」。
- 4f5a172、b096096、d4c4a48、1324c9b　[长截图](../apps/host/src/surface/long.rs)从首页、托盘或截图工具栏进入。单屏内最小 80 × 80，手动开始或暂停，可横向或纵向双向滚动，支持固定栏匹配、调整选区、裁前裁后和缩略预览。开始长截图会忽略当前标注，先确认。仅运行时采集，最多每秒 12 次。拼接数据超过 16 MiB 转到关闭即删除的临时文件，PNG 逐行输出。长边最多 20 万像素、总计 2 亿像素、最多 4096 片。复制和贴图限制见随包说明。长图贴图沿用现有缩放逻辑，尚缺独立滚动浏览。
- e7baf69、795dcda　截图工具栏的[实时贴图](../apps/host/src/surface/live.rs)跟随窗口客户区，支持流畅模式、1 或 5 fps、暂停、继续、重新框选及转为静态。最多跟随两个窗口，单个选区最多 4194304 像素，不跨重启恢复。遮挡、受保护窗口、锁屏和多屏缩放下的实际效果待用户确认。

### 划词和模型

- ea19276、9a32657、e617dfe、67fcbe3　划词浮条按选区末行定位，恢复紧凑按钮、圆角和悬停全名提示。结果窗按工具栏定位，失焦隐藏后保留已开始的回答。尚未重现原版背景模糊。
- 44be103、22c75b7　[结果窗](../apps/ui/src/answer.rs)隐藏空闲 120 秒后可由托盘「恢复最近对话」重新打开。优先显示现有窗口，再取已启用的本地记录或本次运行回收的最近一条。恢复时不请求模型，原功能停用或服务地址、协议、模型变更后只能查看和复制。保存失败时提示，未能交给宿主的对话保留窗口。
- [保存对话到本地](../apps/host/src/ai/transcript.rs)在「划词追问」下，默认关闭。开启后保存已完成的原文、首答和问答，不保存思考过程、失败或中断的轮次。每条序列化上限 2 MiB，最多 20 条，同一对话覆盖更新。当前用户 DPAPI 加密，位置在 %LOCALAPPDATA%\Highlighter-Native\Conversations-v1，关闭时清除该目录下本功能写入的归档和暂存文件。
- 7e5452f　[结果排版](../apps/ui/src/answer/text.rs)支持表格、横向滚动代码块、分级标题、列表、引用和分隔线，保留选区复制与引用。每次回答最多排版 384 块、768 个表格单元和 32 列，超出部分保留文本。
- a61da6c　[剪贴板兼容模式](../apps/host/src/tools/relay/compatibility.rs)开关紧跟「启用划词工具栏」，默认关闭。直接读取失败后仅处理能确认焦点、非密码状态和选区的标准 Edit / RichEdit 控件。原剪贴板为空或只有总计不超过 1 MiB 的文本及区域格式时，向原控件发送一次 WM_COPY，尝试还原原内容，Native 监听跳过中间内容。图片、文件、富文本与私密标记等不借用。第三方剪贴板工具可能看到临时内容，其他程序抢占剪贴板、控件响应过晚等情况不能保证还原。
- 17b0f74、7aab007　[模型页](../apps/ui/src/home/models/wizard.rs)补 Open Code Go、GLM Coding Plan、MiniMax Coding Plan 向导。用户点击「保存并验证」时取模型目录，按套餐筛选，回退目录标明未验证，按功能选择切换或跳过。

### 剪贴板和截图

- 612f72c、1219c21　[主窗口剪贴板设置](../apps/ui/src/home/history.rs)增加原件、缩略图和磁盘软上限，显示普通与置顶数量、占用估算、监听状态和跳过统计。隐藏后可立即、1 分钟或 5 分钟释放缩略图，新配置默认 1 分钟，已有旧策略保留立即释放。仍由独立面板浏览记录。文本和路径 1 MiB、图片像素 64 MiB 的内存限制可能先于设置的预算触发淘汰。
- 09f9f5f、014700d　[图片识字](../apps/ui/src/clipboard/ocr.rs)完成后才打开结果层，取消或切换目标后丢弃过期结果。Esc 回到列表或预览，空结果不能复制。补图片尺寸、行数、置顶和体积信息。已有时间戳按本机时区显示。
- d67391d、68a41ad　从剪贴板所有者采集应用文件名，补来源详情、预览提示和文件数量。原历史索引及内容格式保留，新增的 sources.bin 用当前 Windows 账户加密并绑定对应索引。未确认来源时留空。旧版改写索引后可能丢失来源名。0.4.0 可读旧策略，重新保存剪贴板设置后，0.3.0 无法读取新增容量字段，回退时可能停止记录。
- 3d462b9、704036f　[贴图](../apps/host/src/surface/pin.rs)右键「重新标注」可原位编辑与调整成品样式，取消恢复原贴图。重新标注时「复制」、回车、贴图确认更新原窗口，仅「贴图并复制」写入剪贴板。外框可越过屏幕边缘。遮挡和马赛克先合并，不保留遮挡下的原图。额外底图单张 16 MiB、总计 32 MiB，最多 2000 个标注，超限退回平面图编辑，已裁掉的圆角像素无法恢复。
- 9ecba91、b51b914　[截图翻译](../apps/host/src/surface/ocr/translate.rs)按栏、行距、缩进和列表等分段。每片最多 1200 个 UTF-16 单元，每批最多 24 片、5000 个单元。仅对未匹配、缺失或重复编号的片段串行补译，每张最多额外 24 次请求。网络或认证失败不逐段重试。整段缺译、译文放不下或超过 2000 个定位块、500 段的处理上限时按原坐标保留原文。

## 0.3.0 相对 0.2.0 的交付范围

- [0.3.0 安装包](../dist/Highlighter-Native-Setup-0.3.0-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.3.0-x64.exe.sha256) · 5,467,821 字节 · 未签名。摘要为 933c0282568c99e18f00fe75e0def4d86d056ac3b32749ba7348cb3e14594c26。

以下内容已随 0.3.0 制包，用户暂未反馈实际使用效果。安装包对应源码和随包说明截至 4d61319。

- 9e663e0　[划词工具](../apps/ui/src/home/toolbar.rs) 的「功能与顺序」逐项开关、拖动排序和上移下移。复制、搜索、跳转、单行复制、查历史和收录按启用顺序显示。搜索引擎使用下拉选择。兼容原 Native 的跳转和附加功能开关。翻译、解释和自定义功能见下。
- 59409b0、0ec3ced　[剪贴板设置](../apps/ui/src/home/history.rs) 可设置 100 至 5000 条普通记录和 1 至 365 天保留期，默认 500 条、30 天。置顶不计入普通数量，降低上限可预览并须确认。面板仍按每页 50 条滚动加载，保留最近加载的 150 条显示记录。文字与路径 1 MiB、图片像素 64 MiB 的总量约束仍在，可能提前触发淘汰。
- 4d15985、32b0930、fe04041　按行设置最多 100 个小写 .exe 文件名。排除名单非空时在读取剪贴板内容前跳过匹配或未知来源。设置页可请求清空普通记录或全部记录，确认期间发生记录或操作变化则取消。清空结果区分已写入和文件状态未确认。
- 9f83c85　截图「更多 → 拆图…」和贴图右键「拆图…」打开[独立编辑器](../apps/ui/src/split.rs)。提供智能、均等、精确模式，支持纵向、横向、网格、标尺加线、拖动、坐标修改、撤销重做、选择分块、导出 PNG、取消和重试。智能模式使用本机 OCR 和图像空白分析。当前一次限一个编辑器，原图上限 33,554,432 像素，预览长边 2048 像素，按原图坐标导出。原版大图分块读取和高倍缩放细节仍需补齐。

### 模型、划词及截图翻译

- b503a61、5cdffd1、33dd4db、60d6036、844ce07　主界面新增[模型页](../apps/ui/src/home/models.rs)，有供应商、功能模型、默认参数三个页签。支持供应商预设和自定义地址、手动模型 ID、用户点击后获取和多选导入模型、请求头及五项内置功能分配。配置单独存于当前用户的 Native 设置，使用 Windows DPAPI 保护，密钥不回填，改地址需重新输入。没有读取或迁移原版数据。[划词设置](../apps/ui/src/home/prompts.rs)支持翻译与解释提示词、语言方向、思考强度和追问轮数。
- d7e4c98、b0b5091、e6749f2、166ed02、fe9cefd、0e8f552　选文通过专用管道传给[结果窗](../apps/ui/src/answer.rs)，未配置模型时跳转主界面。翻译和解释分别选模型，按需流式输出，支持折叠思考过程、置顶、失焦隐藏、停止、引用、追问、重生成最近追问和复制。托盘恢复最近仍驻留的对话，最多 3 个窗口，隐藏且空闲 120 秒后释放。暂未做释放后恢复、主动开启本地对话保存或复杂 Markdown 表格排版。追问保留原文、首答和最近完整问答，供应商地址、协议或模型变化后要求重新划词。
- 60f0b27　[剪贴板面板](../apps/ui/src/clipboard.rs)隐藏时释放缩略图、预览和显示列表缓存，不停用监听或删除历史。重开时清空搜索并从第一页加载，缩略图按需创建。
- 86cfd83、46014be、c74e05e、d44e85b　主界面「文本识别翻译」、快捷键、截图工具栏、贴图菜单和识字结果接入[截图翻译](../apps/host/src/surface/ocr/translate.rs)。先显示可操作贴图，本机识别后仅将文字及行号发给用户配置的模型。每批最多 24 行、5000 个 UTF-16 单元，同时最多处理 2 张贴图。按原位置切换原文和译文，翻译失败或无法匹配的行保留原文。当前按行处理，原版段落归并、逐段校正和重试仍需补齐。安装快捷方式启动 highlighter-host.exe，[模型调用](../apps/host/src/ai.rs)由宿主和主界面共用。
- 34ecb87、3c4a5d6、60a169b、d13ed27、c7787da、c526ce2　[自定义 AI 功能](../apps/ui/src/home/custom.rs)支持最多 12 项，名称 16 字、提示词 6000 字，支持选择思考强度、删除确认、启停、与内置动作混合排序。新增项默认沿用划词解释模型，可在「模型 → 功能模型」单独分配。浮条通过私有管道获取名称、编号和顺序，不接收提示词与密钥。保留已有模型分配。
- a0100e6、ac9d0bf　剪贴板分开处理复制和粘贴按钮的按下与松开，改图片右键菜单的焦点和遮挡，补图片预览、识字结果、Esc 分层关闭、Tab 切换和选中文字 Ctrl+C。文本和路径详情上限 64 KiB，整条复制、粘贴使用完整原件。当前识字时先显示进度，原版在识别完成后显示结果层。
- 894aee3　截图工具栏「复制」前增加[成品样式](../apps/host/src/surface/output_style.rs)，含 3 个预设、实时预览、留白、圆角、边框、背景、阴影和撤销。复制和 PNG 支持透明，PDF、收图和贴图窗口使用白底。识字、翻译、表格、拆图使用原选区。单边上限 16384，总像素上限 33,554,432，超过上限回到原图。阴影采用近似计算，既有贴图重新标注和调整样式待补。
- 35c169b、c9f1309、4d61319　版本与说明同步。交付编译时补齐了结果窗和剪贴板容量滑块的 GPUI 鼠标事件类型。

## 历史安装包 0.2.0

[0.2.0 安装包](../dist/Highlighter-Native-Setup-0.2.0-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.2.0-x64.exe.sha256) · 4,646,324 字节 · 未签名。以下保留该包交付时的范围。

## 0.2.0 对用户反馈的处理

| 用户实机反馈 | 本地已实现 | 尚未确认或未完成 |
|---|---|---|
| 安装后没有主界面 | `4d7c665`、`13835f6` 改完成页、开始菜单和桌面快捷方式。普通启动打开 [GPUI 首页](../apps/ui/src/home.rs)。重复启动和双击托盘复用唤起通道，关闭主窗后空闲 5 秒回收界面进程。保留自选目录、截图保留逻辑和仅托盘入口 `--start-to-tray` | 新装、升级、单屏、最小化还原和关闭后唤起均未确认。快捷键与偏好已独立保存，恢复效果待确认 |
| 托盘左键单击无响应 | `b88fe63` 接入 [单击和双击](../apps/host/src/tray.rs)。延后到系统双击间隔结束再分发单击，截图不依赖 F1。游戏模式暂停单击截图 | 不同任务栏和双击速度下的表现未确认 |
| 主屏操作却在副屏显示 | `b88fe63`、`c2a6e45`、`a4e3aef` 按事件坐标或图标位置定位菜单，按实际显示器截图。划词取选文所在屏，剪贴板按操作位置或来源窗口定位 | 混合 DPI、热插拔、负坐标未确认。截图一次覆盖一块屏幕，划词仍需单屏内的单个选区 |
| 贴图自动穿透 | `eef7eda` 新贴图清理透明命中样式，右键弹出当前贴图的菜单，仅「点击穿透 → 开启」主动打开。支持角标悬停、托盘逐张退出、整组恢复。恢复键无法注册时不开启。滚轮缩放，Ctrl+滚轮调透明度，双击关闭 | 已移除右键直接穿透的路径。用户报告的无操作穿透成因仍未确认 |
| 截图工具栏大量缺项 | `4ffea9d`、`ebd1079`、`188c3e8`、`f54d7d7` 增加 [工具栏](../apps/host/src/surface/editor/toolbar.rs)、对象选取、移动、缩放、删除、层级、七色、2/4/8 线宽、取色、椭圆、直线、高亮、马赛克、序号、水印、可导出的放大镜。右键或长按 450 毫秒可选贴图并复制。PNG 默认另存为，支持快速保存和 A4 PDF | 已有工具仍缺多选和部分属性。其余动作见下文 |
| 截图识字 | `3c6af98` 新增[贴图内本机识字](../apps/host/src/surface/ocr.rs)，先显示贴图，再按行覆盖识别结果。可复制全部、切换纯文本、隐藏结果。保留单独的收录识字路径 | Windows OCR 语言、贴图缩放及文字排版未确认。没有接入翻译 |

### 0.2.0 已随包交付的其他功能

- 8712db1、2938d2d 主窗分组侧栏、Ctrl+K 搜索、快捷功能与九项快捷键设置。支持单击录入、右键清除、Esc 取消和冲突提示。偏好单独写入当前用户的 Native 注册表项。
- 3e0fc84、985bb70、429aa33 拖选或双击选词后自动显示浮条，保留独立快捷键。按点击执行搜索、复制、打开网址及可选的单行复制、查历史和收录。游戏模式暂停自动划词。仍受来源控件 UI Automation 支持限制。
- 86b7fc3、7bb58d7、8101160、472ab24 剪贴板按类型筛选和独立置顶筛选，混排图片网格和文本行，每页 50 条。空格看详情，双击或 Enter 复制，Ctrl+Enter 尝试回到原输入位置粘贴。图片支持识字和直接贴图。
- 88b9f7e、2ad53a2 按开关记录文字和链接、图片、文件路径。自动收录的历史使用当前 Windows 账户的 DPAPI 加密，位于 %LOCALAPPDATA%\Highlighter-Native\History-v1。总量限制 150 条，文字和路径 1 MiB，图片像素 64 MiB。启动时清理超过 30 天的普通记录。直接收录仅留在会话内。
- 29a30d6 截图、贴图与剪贴板图片按本机 OCR 文字位置识别表格并导出 XLSX。复杂表头、合并单元格和识别效果尚未确认。
- 5171661、5dd102d 修复发布编译问题并制包。安装程序与本次发布的三个可执行文件配套使用。

## 拒收时的定位记录（历史）

以下保留 `ee401bc` 时的交接内容，描述本轮开发前的源码。当前状态以上方进度为准。

以下五项来自用户实机反馈。源码说明用于定位，目标行为用于后续开发。先修安装后的主界面、托盘与贴图误穿透，随后补齐截图工具栏。划词、剪贴板继续保留在优先范围。

### 1. 安装完成后没有主界面

**目标**　安装结束勾选启动、从开始菜单或桌面快捷方式启动、普通启动，都显示可操作的 Highlighter 首页。取消勾选时不自动启动。再次启动时恢复同一个主窗，最小化则还原，关闭到托盘后可重新打开。单屏可用。只有明确要求仅托盘启动的入口才留在后台。

- [安装脚本](../tools/setup/HighlighterNative.nsi) 的完成页、开始菜单、已有桌面快捷方式更新和新建桌面快捷方式均传 `--show-tools`。这条命令只显示菜单。改动时同步处理全部入口、完成页文案和已有快捷方式。保留 r2 自选安装路径及截图保留逻辑。
- [宿主](../apps/host/src/lib.rs) 的 `run`、`SHOW_TOOLS`、`REOPEN` 和 `open_ui` 需要统一处理首次与已有实例。当前 `open_ui` 无副屏就返回，子进程存在时也可能直接返回。处理可见、最小化、后台、启动中和已退出状态，避免重复建窗。
- [GPUI 入口](../apps/ui/src/main.rs) 的 `Workspace` 是一万条合成消息的演示页。普通启动必须有真实首页和可用功能入口，至少能找到截图、划词、剪贴板及相关设置。示例内容仅留在明确的开发入口。原版参照 `main.js` 的 `createMainWindow('home')` 和 `startToTray` 分流。

### 2. 托盘左键单击没有反应

**按原版交互处理**　普通状态下左键单击触发截图，双击打开或恢复主界面，右键显示菜单。原版 `main/domains/tray/index.js` 的 `click` 调用 `executeFunction('screenshot')`，`double-click` 调用 `createMainWindow('home')`。游戏模式有单击限制。用户指出单击无响应，具体动作取自原版源码。

[宿主托盘回调](../apps/host/src/lib.rs) 目前只有 `WM_RBUTTONUP` 和 `WM_LBUTTONDBLCLK` 分支。补齐单击分发，复用截图命令，不能依赖 F1 已注册。处理单击与双击连续消息，避免一次双击又打开截图。双击与菜单“打开主界面”复用第一项的实例恢复逻辑。

### 3. 在主屏右键托盘，菜单却出现在副屏

**目标**　菜单跟随实际点击位置，在该屏的工作区内靠近托盘弹出。键盘打开时以托盘图标位置为锚点。兼顾左右任务栏、负坐标、缩放及显示器断开。单屏显示完整菜单。

[宿主 `menu`](../apps/host/src/lib.rs) 取到光标坐标后，把副屏外的坐标改成副屏中心，还在单屏时隐藏工具项。去掉正式入口的这两处限制。继续核对 [截图](../apps/host/src/surface.rs)、[划词浮条](../tools/paste-lab/src/bin/selection-toolbar/bar.rs)、[剪贴板](../apps/ui/src/clipboard.rs) 和 [宿主转发](../apps/host/src/tools/relay.rs) 对 `secondary()`、`--secondary` 的强制依赖。产品窗口跟随用户操作所在屏幕，开发窗口的历史放置规则不应影响安装版。

### 4. 截图工具栏缺少大量功能

当前 [editor.rs](../apps/host/src/surface/editor.rs) 的 `BUTTONS` 只有画笔、矩形、箭头、遮挡、文字、撤销、重做、复制、保存、贴图、收图、收录识字。原版先读 `capture/capture.html` 的工具栏，再看 `capture/capture.js` 的事件、工具属性和输出分支。以下差距由静态对照整理，用户没有逐项指定开发顺序。

| 建议顺序 | 原版能力与 Native 缺口 | 实现时保留的行为 |
|---|---|---|
| 编辑已有标注 | 选择、移动、调整大小、删除、层级、调色、2/4/8 线宽、按设置显示取色 | 选中已有对象可继续编辑，撤销和重做包含属性变化。绘制、命中和导出共用原图坐标 |
| 补齐绘制工具 | 椭圆、直线、高亮、马赛克、序号、水印、能作为标注导出的放大镜 | 保留现有实心遮挡。马赛克另有入口。框选时的定位放大镜不能代替导出标注 |
| 贴图与文件输出 | 贴图按钮右键或长按的贴图并复制、拆图，实时贴图，输出样式、PDF、长截图 | 预览、复制、保存和贴图结果一致。工具条、手柄、提示不进入输出。失败时保留编辑现场 |
| 识别和其他动作 | 二维码、表格、识别翻译、文档识别、文字标注、图片转 Markdown / HTML、区域录制 | 逐项接通真实动作和失败反馈。当前送剪贴板面板识字只覆盖其中一条路径 |

工具多时按可用宽度安排分组和更多菜单，避免把按钮压到无法点击。不要用无动作的图标冒充已完成。衔接 [surface.rs](../apps/host/src/surface.rs)、[dib.rs](../apps/host/src/surface/dib.rs)、[labels.rs](../apps/host/src/surface/labels.rs) 和 [export.rs](../apps/host/src/surface/export.rs)。

### 5. 用户贴图后出现自动穿透

**用户反馈有效，触发原因未确认。** 每张新贴图默认关闭穿透，能直接点选、拖动和缩放。右键只打开该图的菜单。用户明确选择“点击穿透 → 开启”后，仅该图穿透。取消菜单、切换焦点、复制、识字、缩放、新建另一张图均不得顺带开启。每张图可单独退出穿透，保留全局恢复作为备用。

- 原版 `pin/pin.js` 的 `contextmenu` 打开菜单，穿透角标悬停可退出。`main/domains/pin/index.js` 处理单窗设置，`main/services/tray-menu.js` 按贴图 ID 提供单独退出入口。
- 当前 [pin.rs](../apps/host/src/surface/pin.rs) 声明 `Interactive` 为默认，`Request::Place` 成功也返回该状态。但 [surface.rs](../apps/host/src/surface.rs) 收到匹配的右键按下和松开后，`pin::request` 直接产生 `Request::Enable`。这是明确的交互偏差，仍不足以解释用户没有操作就穿透的全部情况。
- 下一会话把开启动作收敛到当前贴图明确选中的菜单命令。核对 `Action::Pin` 复用窗口时的扩展样式、`WM_NCHITTEST`、捕获释放、触发贴图的残余鼠标消息和状态同步。关联稳定贴图标识，关闭或过期菜单不能作用到其他贴图。[recovery.rs](../apps/host/src/surface/pin/recovery.rs) 当前提供整组恢复，需补单张退出。恢复入口不可用时保持可交互。

## 0.1.0 时的版本和工作边界（历史）

| 对象 | 已知状态 |
|---|---|
| 用户试用反馈 | 对应已交付开发版。未确认用户实际安装的是哪个构建，不能用本地较新代码反驳反馈 |
| Setup 初版 | `dist/Highlighter-Native-Setup-0.1.0-x64.exe` 固定路径，已被 r2 取代 |
| Setup r2 | `dist/Highlighter-Native-Setup-0.1.0-r2-x64.exe`，`1dd4d72`，未签名，新增路径选择。只确认过静态资源和包内文件，未确认完整安装和迁移体验。保留原包 |
| 本地代码 | `ae58e7d` 及此前的 `2f71a2d`、`113f739` 增加面板唤起保护、Ctrl+J、识字复用。`3fc3c3e` 是本次交接前的文档提交。这些改动没有重新交付，也未解决上述五项问题 |

不要重查两小时录制失败或八小时托盘结果，不要重试创建隔离窗口站。原始记录保留在 [历史进度](progress.md) 与 [历史报告](benchmarks/README.md)，不作为接下来要执行的任务。旧版数据迁移、签名、对外发布和正式替代均未获批准。
