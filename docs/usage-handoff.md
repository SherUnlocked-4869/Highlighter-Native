# Highlighter Native · 用量页跨设备交接

2026-12-17 · 接手人使用 DeepSeek · 目标平台 Windows 11 x64

**本页保留最初的跨设备接入方案。** 用量页已接入。当前请以[最新反馈与源码](handoff.md#usage-chart-update)为准。用户指定的时间粒度为小时、天、月，保留原始账本格式。 页面统计本机 Codex、DeepSeek Harness、OpenCode 的 CLI 用量，无需配置云端模型或登录计费账户。本文可在只有 Native 仓库的设备上使用。末尾有[可直接复制的提示词](#给-deepseek-的提示词)。

## 先定位两个仓库

| 对象 | 本次核对的基线 | 换机操作 |
|---|---|---|
| [Highlighter-Native](https://github.com/SherUnlocked-4869/Highlighter-Native) | `main`，本交接前为 [3a7be9e](https://github.com/SherUnlocked-4869/Highlighter-Native/commit/3a7be9e)，当时工作区版本 0.9.2；随后已在本机构建 0.9.3 安装包 | 使用包含本文的最新 `main`，保留换机后已有的改动。只在这个仓库开发。 |
| [原版 Highlighter](https://github.com/SherUnlocked-4869/Highlighter/tree/620455b6a15295fac8db0a810694a8bf45e6ffc6) | Electron `master`，基线 `620455b6a15295fac8db0a810694a8bf45e6ffc6` | 只读。若已有相邻仓库可用 `git -C ../Highlighter show 620455b:config/routes/usage.js`，否则用下文固定版本链接。无需切换原版分支或安装其依赖。 |

- 路径均相对仓库根目录。本机盘符、Cargo 缓存、原版工作区、安装包和用户数据不随 Git 迁移。换机后先读 [AGENTS.md](../AGENTS.md) 和 [总交接开头](handoff.md#新会话从这里接手)，看 `git status --short --branch`、`git log -5 --oneline`。不要重置工作区或覆盖别人提交。
- [Rust 工具链](../rust-toolchain.toml)为 `1.100.1-x86_64-pc-windows-msvc`，[工作区](../Cargo.toml)使用 Rust 2024、GPUI 0.3.0 和 Win32。只读源码、写代码和文档无需启动任何产品。原版不可访问时可先按本文推进，列明尚未核对的差异。
- **状态**　2026-12-17 已按本文在 Native 仓库完成用量页源码接入，并于四项实机反馈修复后再次重新构建 0.9.3 Setup（31,772,243 字节、SHA-256 `d7a1ab5dd1a8b2611f9846fc6841166bef368d0421873c635642333f0af576be`、源码 `218b0c1`；本地提交自 `12e96dd` 起，未推送、未启动、未实机确认）：主窗现为 10/11 入口，只剩本地搜索。实现范围、有限测试结果、与原版规格的差异及待确认项见[总交接的用量页接入记录](handoff.md#usage-delivery)。本文其余部分保留为原版行为规格与测试边界；新一轮实机反馈优先。

## 第一批做出可用的页面

先打通「从侧栏进入 → 明确启用 → 后台读取一种来源 → 本地汇总 → 近 7 天指标和每日明细 → 刷新不重复」。建议以 Codex 的合成日志先完成这条路径，再补齐另外两个来源和全部交互。每一批按功能本地提交。未接入的来源和面板应诚实显示不可用或待补全，禁止在产品中填入演示数据。

| 顺序 | 改动入口 | 完成条件 |
|---|---|---|
| 1. 入口和授权 | [home.rs](../apps/ui/src/home.rs) 的 `PAGES`、`Home`、`navigate`、侧栏循环与 `Render`，参考 [shots.rs](../apps/ui/src/home/shots.rs) | 建议末尾追加索引 `9`，保留现有 0–8。按[原版导航](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/config/config.html#L31-L36)将显示顺序改为 `[0,6,1,2,9,7,3,4,8,5]`，即剪贴板历史之后、通用之前。单独渲染用量，避免落入关于页。默认关闭，只显示授权说明和已有状态，启用前不枚举日志。 |
| 2. 本地统计 | 在 [host 库](../apps/host/src/lib.rs) 新建 `usage` 模块，在 [GPUI 主窗](../apps/ui/src/home.rs) 新建 `home/usage.rs`，建议按解析、存储、查询和视图拆分 | 真实入口调用同一套 Rust 逻辑。授权开关持久化。先呈现上次成功的数据，扫描时保留仪表盘。重复刷新不翻倍，追加记录只计新增。无文件、无用量、读取失败要能区分。 |
| 3. 完整来源和展示 | 补全 DSH、OpenCode、过滤与图表、项目和会话明细、技能与工具 | 来源独立失败。切换范围后各面板口径一致，过期任务不能覆盖新选择。无明细时仍可读已有汇总。 |
| 4. 价格和数据管理 | 接入版本化价格、导出、导入预览、独立快照和清除确认 | 缺价格不显示成免费。导入不能引起本机总量翻倍。取消清除保留数据。确认后只清理 Native 管理的用量数据。 |
| 5. 入口收尾 | [搜索](../apps/ui/src/home/search.rs)、[侧栏与状态](../apps/ui/src/home/chrome.rs)、[语言表](../crates/platform-win/src/locale)、[使用说明](tools-guide.txt) | Ctrl+K 可定位用量、刷新、覆盖、热力图、快照和自定义日期。只定位，不自动授权或执行操作。标题与提示覆盖简中、繁中和英文。实际接入后再更新导航进度和总交接。 |

**Native 细节**　`PAGES` 自动进入设置搜索，细项参考原版 [settings-search.js](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/config/routes/settings-search.js#L151-L156)。未启用时定位开启按钮。主窗现有内容上限 1028px，默认带大标题，需单独处理已启用仪表盘的宽度和标题。参考图库按需建立子视图，单一纵向滚动容器，离页释放订阅和定时器。宿主的 `OPEN_GALLERY` 等是消息号，不能当作页面索引。无需为此增加托盘菜单或常驻进程。

## 把界面和交互还原到当前原版

以 [usageRenderDashboard](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/config/routes/usage.js#L1798-L1852)、[最终样式和容器断点](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/config/config.css#L1051-L1162)、[原版文案](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/shared/locales/config.js) 为准。原版仓库 `docs/images/usage*.png` 为较早布局，图中覆盖状态在顶部、日期用日周月，新源码已调整。不要照旧图或设计样例排版。

1. **未启用**　[usageRenderConsent](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/config/routes/usage.js#L398-L415) 显示标题、覆盖信息、只读与本地存储说明、开启按钮。首次打开和仅从搜索跳转都不能启动扫描。启用后隐藏重复大标题，保留可访问名称。顶部按需要显示扫描、无数据、读取失败、明细补全中的提示。
2. **工具栏和筛选**　今天、近 7 天（默认）、近 30 天、近 90 天、全部、自定义。右侧 CSV、JSON、导入、刷新和自动刷新间隔。自定义展开起止日期、应用和取消。下方三个筛选为来源、模型、项目，初始为全部。无项目且未选中时禁用。筛选及自动刷新都使用锚定按钮的悬浮列表，打开时不挤动页面。按当前来源和项目取模型选项，避免选中某模型后其他模型消失。切换保留原选择、滚动、焦点、折叠状态和未保存的价格草稿。
3. **六项指标**　会话数及中位数/P90、Token 总量及输入输出、预估费用、缓存读取和命中率、活跃时间及天数、项目数。Token 默认含缓存，切换后扣除缓存读并以零为下限，保留原始计量和费用。明细不可用时区分缺值和实测零。
4. **趋势和排行**　趋势可选 Token、输出、记录、会话、费用、活跃。支持独立悬浮和键盘提示、详情弹窗及小时/日/月粒度。点击日期按需查看 24 个本地整点。项目和模型各取前五，点击联动筛选。热力图默认星期 × 24 小时，切到年度才取 52 周，周一起始，未来日期留空。
5. **明细**　会话可按 Token、费用、活跃排序，搜索标题、ID、项目名和模型，默认 8 条，展开最多 100 条。技能和工具分别默认 5、8 条，展开最多 64 条。每日表只显示活跃日，默认日期倒序，可切换升序。列为日期、总量、未缓存输入、输出、缓存读、命中率、会话、预估费用。底部依次为折叠价格、独立快照、折叠数据源。数据源区显示最近扫描、进度、错误及清除操作。
6. **样式**　内容最大宽 1320px，面板间隔 10px，卡片内距及圆角均为 12px，细边框、无阴影。指标默认两列，内容宽 ≥460px 用三列。≥670px 排行并排，热力图和技能在左，会话在右跨两行。≤419px 指标数字从 23px 缩至 19px。趋势绘图区高 140px，日期居中对齐，柱宽上限 32px。主图展示最后 90 天，详情允许按日翻页和全区间查看月度统计。日表最大高 330px。其余用 Native 主题、输入框和控件。

## 数据规则与源码索引

**隐私边界**　[默认设置](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/main/services/settings-defaults.js#L20-L22)为 `enabled=false`、`prices=[]`。只在产品用户主动开启后读取支持的 CLI 日志。开发和测试使用脱敏样本，禁止扫描开发机真实会话。原版目录、数据库、安装、自启动和用户数据全部只读且不作为 Native 存储。无上传、无账户查询。只保留统计、必要的游标和最少的本机展示信息，不保存提示词、回复、代码或命令参数。标题和项目名也可能敏感，限本机显示，避免写入诊断或报表。

### 来源和账本

按 [usage-tools.js](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/main/services/usage-tools.js)、[扫描分发](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/main/usage-scan-worker.js#L45-L87) 找到 [rollout.js](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/main/vendor/tokentracker/rollout.js) 中的对应函数。用 Rust 实现所需行为，避免把 Node、Electron、TokenTracker CLI 或原版服务引入 Native 运行时。

| 来源 | 默认只读输入，均相对用户主目录 | 易错点 |
|---|---|---|
| Codex | `.codex/sessions/**/rollout-*.jsonl`，支持 `CODEX_HOME` | `parseRolloutIncremental`。按事件上下文归属模型，累计快照取增量，缓存读从输入中拆出。处理分叉继承、损坏行和末尾半行，补全后不漏计、不重计。 |
| DeepSeek Harness（`dsh`） | `.dsh/sessions/<project>/<session>/session.vN.jsonl[.zstd]`，支持 `DSH_HOME`、`TOKENTRACKER_DSH_HOME` | `parseDshIncremental`。流式读取多帧 zstd 和普通 JSONL。识别继承的 seed，区分缓存读、写和输出。 |
| OpenCode | `.local/share/opencode/opencode.db`，支持 `XDG_DATA_HOME` | `readOpencodeDbMessagesIncremental`、`parseOpencodeDbIncremental`。兼容 `message` 与 `session_message` / `session_v2`，按消息去重，跳过用户行和零用量行。只读打开，考虑 WAL 与占用，有限重试失败时保留上次成功数据。 |

显式注入样本根目录时屏蔽真实环境路径，缺文件也不能回落到真实主目录。来源状态分 `ok / absent / empty / unreadable / error`。Cursor 和 TRAE 在原版标为不支持，不计入三项覆盖率，不开发额外采集器。

- **存储**　建议使用 [settings::data_root()](../apps/host/src/settings.rs) 下独立的用量目录，参考 [usage-store.js](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/main/services/usage-store.js) 的 SQLite 表和 [usage-state.js](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/main/services/usage-state.js)。主键为 `(source, model, hour_start)`，时间实际是 **UTC 半小时桶**。同键的绝对值用新值覆盖，保留 24 个月。每来源在同一事务中处理统计增删、明细、游标和状态。游标不重复存整份派生桶。取消或失败不得推进该源游标，其他来源可继续。切换数据根目录或清除时先停止写入、关闭句柄，检查 [迁移逻辑](../apps/host/src/settings/data/backup.rs) 的白名单，不能直接复制打开中的数据库。
- **调度**　[usage-feature.js](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/main/services/usage-feature.js)、[usage-collector.js](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/main/services/usage-collector.js)、[usageDeactivate 和刷新](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/config/routes/usage.js#L2708-L2800)。同一时刻最多一轮扫描，来源串行，I/O 和解压离开 GPUI 渲染线程。首次进入已启用页面请求刷新，自动间隔 1/5/15 分钟或关闭，默认 1 分钟。仅页面可见时触发，自动扫描间隔至少 5 分钟，手动可绕过节流但不并发。状态缓存 30 秒，扫描进度最多每秒 4 次并发出结束通知。筛选只重新查询，切页后丢弃迟到结果。
- **明细**　参考 [scan](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/main/services/usage-detail-scan.js)、[store](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/main/services/usage-detail-store.js)、[query](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/main/services/usage-detail-query.js)。独立维护文件变更戳、会话、项目、技能和工具索引。优先近期文件，旧数据分批续补，不删除总账。参考每批 32 文件、64 MiB、7.5 秒、12000 行，单记录 8 MiB，OpenCode 25000 条或 32 MiB。项目按规整目录生成稳定 ID，展示末级名称。会话按来源和 ID 去重，记录数与会话数分开。活跃时长只加相邻事件满足 `0 < 间隔 < 300 秒` 的差值。待补齐标 `pending`，坏行、截断或不全标 `partial`。明细缺失不抹去可用总账。
- **时间与汇总**　对照 [usageQueryParams](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/config/routes/usage.js#L197-L214)、[日期](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/main/services/usage-time.js)、[查询](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/main/services/usage-query.js)、[参数校验](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/main/ipc/usage-ipc.js)。按所选时区映射本地日历日，注意跨日与夏令时。7/30/90 天都是含今天的滚动范围，转为 `custom` 起止日期。起止日均包含，最多 800 天，拒绝逆序、无效和未来日期。趋势补零至今日。汇总和报表优先 `billable_total_tokens`，回退 `total_tokens`，避免将推理 Token 再加一次。缓存命中率为缓存读除以未缓存输入、缓存读、缓存写三项之和，分母为零显示「—」。
- **费用**　[usage-pricing.js](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/main/services/usage-pricing.js) 和 [usage-format.js](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/shared/usage-format.js)。手填人民币/百万 Token，模型与生效日组合唯一，最多 100 条。取统计当天已生效的最近一版。费用为未缓存输入、缓存读、缓存写、输出分别乘单价后求和再除以一百万，未填缓存写价回退输入价。未定价项不参与金额，区分无活动、未定价、部分计价、零费用、已计价。图表用问号、红顶、短横区分未定价、部分计价、零费用。调价使缓存失效。
- **交换**　[usage-export.js](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/main/services/usage-export.js)、[usage-snapshot-store.js](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/main/services/usage-snapshot-store.js)。CSV/JSON 只导出当前筛选的聚合数据及必要的计价信息，不带会话正文、标题、原始路径。只导入 `usage-daily-aggregate` v1 JSON，先预览，确认时重新校验。上限 8 MiB、4000 条按日汇总记录、范围 800 天。同一快照重复导入不新增，其他快照与已导入区间相交时拒绝，即使来源不同。最多 240 份，快照单独存储，保持与本机统计分离。清除前说明会移除本机索引和导入快照，保留来源文件。

## 另一台设备的有限测试

**用户允许另一台设备上的 DeepSeek 为本次用量页开发做有限测试。** 这是对仓库默认停止测试的特定例外。本机交接不执行测试。以功能开发为主，按本次实际改动挑选少量离线用例，允许这些用例所需的编译。无需跑完下表。不要执行全仓测试、CI、探针、基准、长测、采样或 UI 自动化，不启动 Native 或原版，不安装、不打包。

| 改到哪一层 | 可选的小范围用例与可观察结果 |
|---|---|
| 授权和解析 | 未开启时注入的扫描器调用次数为 0。合成 Codex 日志含累计快照和半行，连续读两遍总量不变，补全后只新增一次。没有来源文件时不读真实主目录。 |
| 三来源和时间 | 原版[合成样本](https://github.com/SherUnlocked-4869/Highlighter/tree/620455b6a15295fac8db0a810694a8bf45e6ffc6/test/fixtures/usage/home)和[静态期望值](https://github.com/SherUnlocked-4869/Highlighter/tree/620455b6a15295fac8db0a810694a8bf45e6ffc6/test/fixtures/usage/golden)可只读参考。固定日期覆盖 2026-03-14 至 16，避免用今天作为样本时钟。仅 Codex 对照 `queue-rows.json` 前四桶，共 30,250 Token。三来源齐全再对照 `summary.json` 的 11 桶、52,590 Token、12 条 `conversation_count`，不要把 12 当去重会话数。对照 UTC 与上海跨日归属。 |
| 明细或价格 | 样本有损坏和截断行，允许明细 `partial`，总账仍可读取。用独立完整的合成事件核对非零工具/技能计数，可参考 [usage-details.test.js](https://github.com/SherUnlocked-4869/Highlighter/blob/620455b6a15295fac8db0a810694a8bf45e6ffc6/test/usage-details.test.js)。分别覆盖未定价、部分计价、真实零价或跨生效日，按本次改动选择。 |
| 导入或界面状态 | 同快照不重复新增，异 ID 日期交叉不允许合并，清除不触碰来源。也可单独测查询序号失效，切换筛选后慢响应不能覆盖最新结果。 |

样本不可用时用 Rust 内联最小合成记录。只在 Native 仓库的 `.tmp*/` 放临时副本，原版样本不就地写入。不要运行原版脚本、读取真实日志、提交用户数据或将真实会话发给模型。

基线尚无用量专项测试。新增相应模块后，从下列命令中选匹配的一条，按真实模块名缩小过滤词。确认输出中确实运行了预期用例，零匹配、依赖缺失或未运行均不能写成通过。

```powershell
cargo test -p highlighter-host --lib usage::
cargo test -p highlighter-native --bin highlighter-native home::usage::
```

仅做对应逻辑的单元测试。不要直接运行 `cargo test`、`--workspace` 或启动程序的集成测试。完成后列出提交、实际命令和结果、未做项、用户实机待确认项。更新 [总交接](handoff.md) 与 [进度](progress.md)，保持版本号，默认只做本地提交。此次文档推送授权不延续到下一轮开发。

## 给 DeepSeek 的提示词

在另一台设备上打开包含本文的 Highlighter-Native 仓库，将下面整段作为用户消息发送。

```text
请接手当前 Highlighter-Native 仓库。先读 AGENTS.md、docs/handoff.md 开头与后续优先级、docs/usage-handoff.md，查看 Git 状态和最近提交，保留已有改动。「工具设置 → 用量」已接入，请以总交接的当前进度和后续缺口为准，避免重复接入。按功能小粒度本地提交，不推送。

以交接文档固定的 Highlighter 原版源码为只读参照，保持原版交互、页面顺序和浅色与深色样式。使用 Rust、GPUI 和 Windows 本机能力。先打通侧栏入口、默认关闭和明确授权、Codex 增量统计、近 7 天指标和每日明细，再继续 DeepSeek Harness、OpenCode、筛选、趋势与热力图、项目和会话、技能与工具、价格、导入导出和清除。按文档处理半小时桶、去重、时区和隐私。原版不可访问时按交接中的明确规则继续，记录待核对项。不要停在方案、空页面或假数据。

我允许你在这台设备上仅针对本次用量改动做有限的离线单元测试，以及这些测试所需的编译。这是 AGENTS.md 默认停止测试的特定例外。只挑与改动直接相关的少量用例，用合成或脱敏样本。不要读取真实会话，不跑全仓测试、CI、探针或 UI 自动化，不启动应用、不安装、不打包。保持现有排除范围，不改原版和用户数据。

完成后更新交接和进度，说明本地提交、实际实现、有限测试的命令与结果、未实现项和实机待确认项。未运行和零匹配都不能算通过。
```
