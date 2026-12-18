# Highlighter Native · DeepSeek 开发交接

2026-12-17 · Windows 11 x64 · Rust 2024 / GPUI 0.3.0 / Win32 · [最新接手提示词与开发说明](region-recording-handoff.md)

**截图工具栏「区域录制」已接入并纳入 0.9.3 包；下一步按[后续开发清单](development-roadmap.md)从 P0-1 窗口录制继续。** 下方本地搜索提示词、测试例外和推送状态保留为当时记录。

## 从哪里继续

**接手结果（2026-12-17）**　先核对用户新增实机附件，均对应交接前已按[用量筛选与趋势改版](handoff.md#usage-chart-update)处理的反馈，没有更新的问题。因此按本页实现「工具设置 → 本地搜索」源码；随后用户又明确授权开始视频录制，已完成[首批录屏源码接入](handoff.md#视频录制首批接入源码未打包)与[本地搜索接手记录](#本地搜索接手记录)。当前主窗源码含原 10 个入口 + 本地搜索 + 录屏共 12 个目标入口。**未构建、未打包、未安装、未推送；最新交付仍是 20:01 的 0.9.3，不含本地搜索和录屏。** 后续先处理用户新实机反馈，再补录屏/本地搜索收尾或下方缺口。

- 只在 [Highlighter-Native](https://github.com/SherUnlocked-4869/Highlighter-Native) 工作。先看 [AGENTS.md](../AGENTS.md)、[总交接](handoff.md#新会话从这里接手)，再看 `git status --short --branch`、`git log -8 --oneline`。本次交接前已推送的 `main` 为 [2da8730](https://github.com/SherUnlocked-4869/Highlighter-Native/commit/2da87300fd89dda06a1af46d4cd989a1a1e7875a)。若分支更新，先读后续改动，保留工作区、用户附件和历史安装包，别重置到这个提交。
- **交付基线**　0.9.3 Setup 于 20:01 按 `51dd551` 构建，程序变更至 `c3c8c21`，`2da8730` 只更新交付记录。[包与摘要](handoff.md#最近交付和安装说明)留在制包设备，31,846,807 字节，SHA-256 前缀 `a5f64d6a3ecb`。同版本有多次制包，先按摘要区分。仅核对过 14 项载荷哈希，未跑本轮功能测试、CI 或安装，尚无新版实机结论。
- 原版 [Highlighter 固定提交 620455b](https://github.com/SherUnlocked-4869/Highlighter/tree/620455b6a15295fac8db0a810694a8bf45e6ffc6) 只读。有相邻仓库时可用 `git -C ../Highlighter show 620455b:search/search-utils.js` 阅读。换机无原版时用下文链接或行为说明推进，记录还没核对的部分。不要运行、修改或依赖原版安装、文件、索引目录或自启动项。
- 当时排除的[设备电量页](progress.md#peripheral-battery)已按用户后续要求接入，只读外设。独立 AI 对话页和独立翻译页继续排除。**视频录制已由用户 2026-12-17 晚新授权开始首批接入**（见[首批录屏记录](handoff.md#视频录制首批接入源码未打包)）。保留手动选择安装目录，生产入口支持单屏、多屏，不强加 `--secondary`。版本保持 0.9.3，按功能小粒度本地提交。上次打包、推送授权已用完。

## 本地搜索怎么接

下面是建议开发顺序。**第一批要能从设置打开独立面板，查询已有 Everything 实例，选中结果并打开或定位。** 若本机没有索引服务，应有明确状态。不要在产品里塞示例数据、静默扫描整盘或仅添加空导航。开发时通过阅读实现与少量离线用例推进，实际运行留给用户。

| 顺序 | Native 落点 | 做到什么程度 |
|---|---|---|
| 1. 设置与入口 | [主窗](../apps/ui/src/home.rs) 的 `PAGES`、`sidebar`、`navigate`、`render`、`QUICK_GROUPS`，[设置搜索](../apps/ui/src/home/search.rs)，[设置存储](../apps/host/src/settings.rs)和[备份白名单](../apps/host/src/settings/data/profile.rs) | 建议追加页号 10，保留现有页号，在「划词工具」与「剪贴板历史」之间显示。Ctrl+K 只定位到设置行。提供服务状态、打开面板、匹配路径、结果上限、内置服务选项、分类编辑。兼顾简中、繁中、英文和深浅色。 |
| 2. 查询与状态 | [宿主库](../apps/host/src/lib.rs)新增独立搜索模块。可参考原版 [Rust 查询桥](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/native/everything-search/src/main.rs) 的 `WM_COPYDATA`、`QUERY2W`、应答 ID 与结果解析 | 先接已有实例。分离状态读取、查询和结果解析，后台执行。校验响应来源、长度、偏移和 ID。服务未运行、权限或通信异常、索引加载中、已就绪但无命中分别呈现。 |
| 3. 面板与操作 | [宿主命令](../apps/host/src/home.rs)、[热键](../apps/host/src/tools/keys.rs)、[托盘菜单](../apps/host/src/lib.rs#L286)和[菜单定位](../apps/host/src/tray.rs)、[GPUI 入口](../apps/ui/src/main.rs)。参考[剪贴板面板](../apps/ui/src/clipboard.rs)和[异步搜索](../apps/ui/src/clipboard/search.rs) | 默认 Alt+F、托盘、快捷功能和设置按钮共用一个面板。联动 `KEY_COMMANDS` 与热键注册，保留已有快捷键编号、冲突提示和游戏模式。完成分类、排序、分页、打开、定位和复制路径。 |
| 4. 补齐体验和依赖 | [悬浮选择器](../apps/ui/src/home/filter_popup.rs)、[语言表](../crates/platform-win/src/locale/)、[安装脚本](../tools/setup/build.ps1) | 排序沿用紧凑悬浮、勾选和避边，不撑开布局。补图标、Space 预览、文件拖出和窗口回收。内置 Everything 需单独落实来源、版本、许可、资源清单及退出策略。当前安装包未包含它，缺资源时说明限制，不借用原版二进制。 |

### 对齐原版的关键行为

1. **设置。** 对照[设置页](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/config/routes/local-search.js)与[默认值](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/main/services/settings-defaults.js#L152-L159)。匹配路径和内置服务兜底默认开，每次查询上限 600，范围 100–2000，失焦或 Enter 保存。每页 30，按修改时间降序。分类保留草稿，可添加、删除、恢复默认，显式保存时至少一个有效名称。「全部」允许空规则。十个默认分类、八种排序和扩展名规则见[搜索工具函数](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/search/search-utils.js#L10-L140)。
2. **服务。** [原版服务](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/main/services/everything-service.js)进入设置页只读状态，5 秒内复用，不拉起索引。实际打开面板才按需连接。已有实例优先，只有无实例、允许兜底且资源齐备才启动 Native 自有实例。IPC 不通时提示权限问题，不重复启动。就绪要求 `running && dbLoaded && queryAnswered`，空索引也能正常应答。参考原版等待就绪 30 秒、查询 8 秒、同请求合并、最多缓存 24 组、桥接进程空闲 120 秒释放。不得关闭用户自行启动的 Everything。
3. **查询。** [原版输入和结果](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/search/search.js#L524-L705)空白不查，输入防抖 60 ms，切词、切分类、清空或关闭时丢弃旧回包。关键词后附分类规则，拼好后上限 2048 个 UTF-16 代码单元。关闭路径匹配时仅查名称。开启时普通词查名称和路径两路，含路径分隔符仅查路径。保留成功的批次，完整路径忽略大小写去重。单批保留原序，多批按用户排序再按完整路径升序，total 取各批最大值。滚动或向下选中时按页追加，保留当前选择。
4. **窗口。** [窗口和预览](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/main/domains/search/index.js)默认 840×620，最小 620×420，按鼠标所在工作区水平居中、纵向在剩余空间的 1/3 处，窄屏注意避边。再次唤起或失焦隐藏，60 秒后可回收。关键词与当前分类仅进程内恢复，排序与路径开关持久化。顶部输入和分类，中间虚拟列表，底栏显示状态、匹配路径、排序和数量。外观可对照[浅色](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/design-demos/shots/surfaces/search.light.png)和[深色](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/design-demos/shots/surfaces/search.dark.png)。
5. **操作。** 单击选中，上下键移动，双击或 Enter 打开，输入框 Enter 无选择时用首条，Ctrl+Enter 定位。行内可定位或复制路径。输入法组合时不拦截确认键。选中后 Space 切换只读预览，未选中保留空格输入，Esc 先关预览再藏窗。操作前校验结果路径，不拼接 shell 命令。仅用户主动预览时读取内容，文本最多 512 KiB，图片最多 24 MiB，二进制或未知类型只显示元数据。文件可拖出，目录不可拖出。搜索词、完整路径与预览内容不进诊断或同步数据。

## 已交付的改动和剩余工作

- **有筛选或趋势反馈时**，先核对安装包摘要和复现步骤。六处菜单共用 [Picker](../apps/ui/src/home/filter_popup.rs)，覆盖用量的 AI 工具、模型、项目、自动刷新和截图历史的来源、标签。固定触发器，浮层不推页面，选中项打勾，10 项起可搜索。Token 含缓存为一键切换。保留这些行为。
- **用量方案 A**　[窄柱主图](../apps/ui/src/home/usage/trend.rs)显示区间最后 90 天。[趋势详情](../apps/ui/src/home/usage/detail.rs)沿用六项指标、筛选和缓存口径，可翻日、按全区间看月、按需查看当地一天 24 个整点。[宿主查询](../apps/host/src/usage/query.rs)按各粒度去重会话，费用按每日生效价汇总。界面只提供小时、天、月。旧 UTC 半小时桶仅用于账本兼容，不恢复半小时视图。
- **仍待实机确认**　弹层焦点、嵌套滚动、窗口边界、DPI、深浅色、快速切换日期和统计值，以及[此前四项修复](handoff.md#feedback-093)。之前少量用量测试的结果只对应当时源码，不能说明新趋势或本地搜索已验证。
- **后续缺口**　[用量](usage-handoff.md)还需价格行内编辑与草稿、来源大小与时区、Codex 文件偏移和 DSH 序号增量、DSH 继承记录口径、备份范围。其他待办包括多栏和竖排 OCR、长图与表格、行内公式、语言切换、数据导入和更新渠道，详见[优先级](handoff.md#后续优先级)。有用户新反馈随时调整。

## 本轮 DeepSeek 的有限测试

用户仅对本次 DeepSeek 接手开发放宽默认停止测试的约定。可为改动新增和运行少量直接相关的离线单元测试，允许必要的局部编译。优先开发，按改动选择，以下是备选，非一整套必跑任务。

| 改动 | 可选合成用例与期望 |
|---|---|
| 查询规划 | 空输入发出 0 次请求，路径匹配开启时 `report` 发出 2 次、`docs/report` 发出 1 次，关闭时只查名称。 |
| 结果与状态 | 两批含大小写不同的同一路径仅留一条，主键相同按路径排序。先发 A 后发 B，B 返回后 A 不得覆盖。就绪且零结果与查询超时分别显示。 |
| 解析与生命周期 | 用内存字节构造越界偏移、截断响应和旧应答 ID，拒绝错误数据。模拟外部实例，退出时关闭它的次数为 0。 |
| 若改用量查询 | 固定时区，同一会话在 09:05 和 09:35 各一条，只进 09 时一格，记录两条、会话一个。跨日同会话月内只算一次，费用分别按两天生效价累加。 |

若在 `highlighter-host` 中新增了 `local_search` 模块，可按实际测试名进一步收窄，例如 `cargo test --locked --offline -p highlighter-host --lib local_search::`。此模块在交接基线尚不存在。只处理用量反馈时改用对应的具体测试名。历史 UI 测试曾因 [Stop 枚举的旧引用](../apps/ui/src/clipboard/navigation.rs#L312-L315) 编译受阻，不要为此扩大任务范围。依赖缺失、编译失败、零匹配、跳过与通过分别记录。

只用合成或脱敏样本，临时文件放本仓库 `.tmp*/`。不要读取真实会话、剪贴板、搜索索引或用户文件。不跑全仓测试、CI、基准、长测、探针、后台采样或 UI 自动化，不启动 Native、原版或 Everything，不安装、不重打包。更新 [总交接](handoff.md) 和 [进度](progress.md)，涉及用户操作再改 [使用说明](tools-guide.txt)。交代本地提交、实际命令及用例数、跳过或阻塞原因、未完成项、是否已入包和实机待确认项。


## 给 DeepSeek 的提示词（接手前留存）

将下段作为用户消息发送。若另一台设备只有 `2da8730`，把这份 Markdown 一起发给 DeepSeek。文中的相对链接以 Native 仓库的 `docs/` 目录为起点。

```text
请接手 Highlighter-Native 继续开发。先读 AGENTS.md、docs/handoff.md 开头及 docs/deepseek-handoff.md（仓库里没有就读我附的同名文档），检查 Git 状态与最近提交，保留已有改动。0.9.3 的六处悬浮菜单和方案 A 小时、天、月趋势已交付，待实机确认，别重复接入用量或恢复半小时界面。

有我新增的实机反馈就优先修。没有新反馈时直接做「工具设置 → 本地搜索」，保留 Ctrl+K 设置定位。按交接中的原版只读参照，先打通设置、Alt+F 独立面板、Everything 真实查询、打开和定位，再补分类、排序、预览及资源管理，不停在方案或占位页。保持原版交互和深浅色样式，遵守项目排除范围。

我允许 DeepSeek 本轮仅针对实际改动新增和运行少量离线单元测试及必要的局部编译，作为默认停测规则的例外。只用合成或脱敏样本，不读真实用户数据，不运行全仓测试、CI、探针或 UI 自动化，不启动应用或 Everything，不安装、不打包。按功能小粒度本地提交，不推送。完成后更新交接和进度，列出提交、实际测试命令和结果、未完成项和实机待确认项。未运行或零匹配不能写成通过。
```

## 本地搜索接手记录

按本页顺序完成首批本地搜索源码接入（2026-12-17，**未构建、未打包、未安装、未推送，最新交付仍是 20:01 的 0.9.3 Setup；该包不含本地搜索**）。当前主窗源码为 **11/11** 一级入口，设置页位于「划词工具」与「剪贴板历史」之间。

| 提交 | 范围 |
|---|---|
| `7deaa5e` | 本地搜索设置存储 `LocalSearchV1`、校验、备份白名单与恢复默认移除。 |
| `4b6021b` | 宿主侧只读 Everything IPC（候选排序、`QUERY2W` 校验、状态/空索引、24 项缓存、失败重选一次）、打开/定位、受限 Quick Look、`LOCAL_SEARCH=58` 热键/托盘/子进程生命周期。 |
| `1d2706a` | `--local-search-ui` 独立面板、结果列表、空格预览、隐藏 60 秒回收与三语语言表。 |
| `b9fcbdb` | 主窗页号 10 设置页、导航、Ctrl+K 定位、快捷功能/Alt+F/托盘入口和设置页分栏。 |
| `83317ef` | 搜索结果每页 30 条，滚动接近底部或向下选中时追加。 |
| `139bc71` | 修正滚动接近底部判断中的偏移方向。 |

**已实现**　默认关闭的只读外接 Everything（不启动/关闭外部实例）；无实例、通信异常、索引未就绪和就绪空索引各有独立状态。设置含匹配路径、上限 100–2000（默认 600，失焦/Enter 保存夹取）、八种排序、分类草稿/保存/恢复、三语标签。面板按鼠标工作区定位，60 ms 防抖、名称/路径双查询、大小写无关全路径去重与整批排序、旧请求序号丢弃、行内复制/定位、Enter/双击打开、Ctrl+Enter 定位、Space 预览（512 KiB 文本、24 MiB 图片、JSON 格式化、元数据）与 Esc 逐层关闭。Ctrl+K 只定位设置行。

**有限离线验证**　`cargo test -p highlighter-host --lib local_search:: --offline` 5 passed；`cargo test -p highlighter-host --lib settings::search:: --offline` 1 passed；`cargo check -p highlighter-host --bins --offline` 与 `cargo check -p highlighter-native --bin highlighter-native --offline` 通过（仅有既有 UI 未使用代码警告）。没有运行 UI/全仓测试、CI、探针、自动化或真实日志读取，没有启动、安装、打包或推送。

**未完成 / 原版差异 / 待实机确认**　本版未随包提供 Everything，`use_bundled_everything` 仅保存开关，内置启动不可用并在设置页说明；没有逐文件 Shell 图标、文件拖出，Markdown/代码按纯文本显示，avif 图片回退到元数据；没有资源管理器菜单/拖拽等资源管理扩展。搜索面板、设置页、热键/托盘唤起、焦点与前景切换、Win32 IPC 对本机 Everything 的实际连通、预览布局和深浅色均待用户安装实机确认。当前最新安装包仍是 20:01 的 0.9.3，不含这些提交。

## 视频录制首批接手记录（用户后续授权）

用户 2026-12-17 晚明确「视频录制相关功能也可以开始了」，随后要求继续剩余部分。已完成首批全屏画面录制及第二批控制条/暂停继续/最近列表/WASAPI 默认播放设备系统声音（失败回退无声），不修改此前排除的独立 AI 对话/翻译页和设备电量页。提交 `35beb5f`、`fab836f`、`a3989a2`、`e0f0e7c`、`c49d534`、`ebaa17c`，详见[总交接](handoff.md#视频录制首批接入源码未打包)。

**已实现**　侧栏页号 11「录屏」；选择活动显示器并保存；帧率 5/16/24/30/60（默认 24）、画质 standard/high/ultra、倒计时 0/3/5；开始/停止与状态/计时/错误轮询；托盘开始/停止与打开工作台；保存到用户视频目录下 `Highlighter Native/录屏`；宿主退出先结束并保存当前文件。仅画面（video-only WebM/VP8），依赖安装目录/`tools` 或 PATH 中的 FFmpeg + libvpx。

**有限离线验证**　`cargo test -p highlighter-host --lib recording:: --offline` 2 passed；`cargo test -p highlighter-host --lib settings::recording:: --offline` 1 passed；`cargo check -p highlighter-host --bins --offline` 与 `cargo check -p highlighter-native --bin highlighter-native --offline` 通过（既有 UI 警告）。未运行 FFmpeg/WGC 实机采集、UI/全仓测试、CI、自动化或探针，未启动、安装、打包、推送。

**当前未完成 / 风险**　已补独立控制条、暂停继续、托盘暂停/停止、最近录制列表与系统声音回环（无麦克风/增益/混音，音频失败静默回退无声）；仍无全局录制快捷键、区域/单窗、项目式历史/回放/剪辑/MP4 导出，FFmpeg + libvorbis 未随包。WGC/WASAPI 实机启动与权限、多屏/DPI/HDR、暂停时间轴/静音补齐/音画同步、编码性能、控制条置顶与排除捕获、文件可播放性、轮询与退出收尾均需实机确认。
