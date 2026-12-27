# 待办、剪贴板、译文核对与划词开发验证

2026-12-27 · Windows x64 · [详细计划](plan-text.md)随总计划 `aed3ce4` 先行提交。以下六项已接入实际业务和界面。本次在工作区做离线自动验证，未启动产品、访问用户历史、发出真实模型请求、写入系统剪贴板、制包、安装或推送。新功能不属于旧版 0.9.4.8 已确认范围。

## 提交与操作

| 项目 | 本地提交与实现 | 使用步骤及首版边界 |
|---|---|---|
| T01 | `baec514`、`c81d22a` · [时间索引](../../apps/host/src/todo/recognize/times.rs)、[展示](../../apps/ui/src/todo/import/view/tasks/timing.rs) | 转为待办后核对勾选范围，主动点「AI 分析」。有可做时间或截止建议时点「核对时间」，查看分析时的本地分钟、可见非空行号及高亮片段。同一时刻在多处出现时用「下一处」切换。手改或清除撤掉该字段依据，查看依据不再发出模型请求。 |
| T03 | `883769c`、`496217e` · [比较](../../apps/ui/src/clipboard/merge/compare.rs)、[对齐](../../apps/ui/src/clipboard/merge/diff.rs) | 剪贴板点「合并」或按 Ctrl+M，按顺序勾选两条纯文本，点「比较」。用左右键或「上一处 / 下一处」循环，点「交换」反转方向，「显示空白」切换符号。Esc 或「继续选择」保留勾选。比较中 Ctrl+Enter 不写出。 |
| T02 | `0ac5a86` · [绑定输入](../../apps/host/src/surface/ocr/translate.rs)、[核对](../../apps/host/src/comparison/audit.rs)、[阅读](../../apps/ui/src/review/audit.rs) | 截图分段翻译进入「对照」，点「待复核 N · 下一处」，逐段看校对稿或识别文字与译文之间缺少、多出的数字及变量次数。可「忽略本次」或编辑译文保存后重核。跳过、忙碌、缺译和失去对应输入时明确标为未核对。 |
| U03 | `a765be8`、`5487685` · [选区与复制](../../apps/ui/src/clipboard/sheet/moment.rs)、[日期换算](../../apps/ui/src/clipboard/sheet/moment/time.rs) | 剪贴板纯文字「查看全文」，拖选一个完整会期或纯数字，点「换成本地时间」。纯数字再选 Unix 秒或毫秒。核对星期、时钟、偏移和跨日差后点「复制结果」。Tab 可到达这些按钮。按住 Shift 复制可请求跳过历史。Esc 先收起试算，原记录保留。 |
| T06 | `8908a71` · [试算](../../apps/host/src/todo/repeat.rs)、[规则面板](../../apps/ui/src/todo/repetition.rs) | 待办详情「更多任务操作 → 设置重复」，已有规则也可直接点「重复」。选择规则或修改间隔天数，按「若现在完成」处的本地分钟查看下次可做、计划、截止和最早待提醒。「刷新试算」主动重算，保存只改规则，真正完成任务才可能生成后续。 |
| R05 | `6d232f3` · [换算](../../tools/paste-lab/src/bin/selection-toolbar/units.rs)、[浮条布局](../../tools/paste-lab/src/bin/selection-toolbar/model.rs) | 在现有划词入口选中完整数值及单位，浮条可容纳时多出两项换算值。点击其中一项才复制，Shift 复用私密复制。禁用复制或浮条放不下时保留普通操作。`5 MiB` 可得到 `5.24288 MB` 或 `5242880 B`，`2 GiB` 可得到 `2048 MiB`，`1.5 h` 可得到 `90 min`。 |

### 明确限制

- **T01** 仅查找本次实际送出的勾选文字。相同数值不能证明任务归属和截止含义。只给日期的建议会注明默认可做 00:00 或截止 23:59。常见时区标记、可能表示负时区的 `-08:00` 等不按本地时间指认。建议时段用「至」或带空格的连接号。本机停服建议沿用有效空清单时的既有回退条件。
- **T03** 两条原文合计不超过 256 KiB，每条最多 8192 逻辑行。保留原有行尾、空格和字素簇。去掉相同首尾后，对齐矩阵超过 30 万格会标注「未自动对齐」，按行号比。长行展示差异起点及附近文字，单个字素超过 512 字节会以长度标示。不可读、撤销或超限不判为一致。
- **T02** 仅覆盖分段翻译。先识别 `{name}`、`{0}`、`%s`、`%d`，再按值与次数核查数字、百分号和部分常用单位。标点、单位或格式变化只提示人工核对。单侧最多 64 KiB、512 次命中，每个数字或变量最多 32 字节，每侧列 4 种差异，余项注明。整图直译、语义正确性、全部单位和各语种数字等价不在此范围。
- **U03** 最长 96 字节，只解析一个完整值。支持 `2026-12-31 18:30 UTC`、`2026-12-31T23:30:00+05:00`、Z 后缀及带秒的 1 至 3 位小数。保留秒和毫秒精度。纯数字按 UTC 日计算跨日差。拒绝 CST、未给偏移、未知偏移 `-00:00`、无效日期、超出 1601 至 9999 年或本机时区接口失败。换算打开期间锁住整条复制和粘贴，Ctrl+C 仍复制选区原文。
- **T06** 预演复用完成条件、原始月日、工作日、提醒重排与后续判定。已有后续直接展示实际日期及状态，已完成、跳过或回收站记录不会列出待发提醒。试算不写任务、统计和回执，不增加轮询。保存或完成时仍需通过届时的任务库校验。
- **R05** 首版限非负十进制数，最多 15 位整数和 6 位小数。容量 B、KB、KiB、MB、MiB、GB、GiB，时长 ms、s、min、h，长度 mm、cm、m、km。米需分隔空格。`5m`、`5 Mb`、前导零编号、逗号、网址和混合选文不会触发。最多显示 12 位小数，舍入带「约」，复制保留该标记。

## 离线验证

最后一次定向回归通过宿主 68 项、界面 76 项、划词浮条 19 项。过滤词 `comparison::` 和 `review::` 也命中已有图库比较与本地搜索预览。统计包含既有回归用例。开发中曾遇到并行修改图库和取色模块造成的暂时编译错误，待接口就绪后已复跑通过。

```powershell
cargo test --locked --offline -p highlighter-host --lib -- todo::recognize ai::todo::tests::notice_dates ai::todo::tests::outage_window ai::todo::tests::required_fields comparison:: surface::ocr::paragraphs surface::ocr::translate::tests todo::repeat todo::series todo::tests::recurring todo::tests::repeated todo::tests::weekday_gap todo::tests::skipping todo::alarm
cargo test --locked --offline -p highlighter-native --bin highlighter-native -- todo::import::view::tasks::timing todo::import::draft clipboard::merge clipboard::updates clipboard::sheet clipboard::task_transfer clipboard::interaction_a_ocr_copy clipboard::live_tools_ctrl_enter review:: clipboard::navigation
cargo test --locked --offline -p paste-lab --bin selection-toolbar -- model:: bar::paint::tests bar::ocr_preview_wraps bar::interaction_a_interrupted bar::a_guessed_address
```

- 宿主以 2032 年闰日、重复时刻、只给日期、明确 23:59、时区和停服片段核对 T01。T02 用合成回复验证识别 150、校对 15、正确译为 15、误译回 150、改成 16 后失败、恢复旧人工稿、重排及重复变量、旧消息读取。T06 在内存副本中比较真实完成和试算，覆盖月底回到 31 日、工作日、提前完成、无截止的提醒、已有后续、前置、非法间隔和越界。
- 界面用合成文本和受保护的临时原件验证 T03 的 70 KiB 后单字差异、CRLF/LF、NBSP、零宽空格、组合音标、家庭表情、增删方向、重复行、尾部截断、超限同文和原件损坏。U03 注入 UTC+08:00 和夏令时回拨规则，核对 2027 年 1 月 1 日凌晨 02:30、Unix 毫秒 `1798741800123` 保留 .123、负时间戳、系统失败、来源、策略、选区及原件身份变化。R05 使用实际浮条布局和离屏位图，核对不同缩放、OCR 区域、按下后移动及 Shift 变化。
- 独立 GPUI TestPlatform 全套待办 **90/90** 通过。含真实控件模拟的时间依据撤销与重复间隔试填、刷新和取消。第一次新测试误点仅在已有规则时可见的「重复」，改走首次设置路径后复跑通过。未打开可见产品窗口。该次完整复验早于时区缩写收紧和剪贴板键盘补强，相关定向回归随后执行。

### 可选 GPUI 环境

默认 Cargo 缓存缺少可选测试依赖。以下是本次在仓库根目录的 PowerShell 步骤，复现时使用空的专用目录，已有离线依赖可直接运行脚本。前两行只复制既有缓存的索引和压缩包，不动来源目录。脚本默认离线，其临时清单自动清理。隔离根目录交由总集成验证继续复用，完成后统一清理。

```powershell
New-Item -ItemType Directory -Path .tmp-text-cargo-1227/registry
foreach ($piece in @("index", "cache")) {
    Copy-Item -LiteralPath ".tmp-todo-dropdown-1227/cargo/registry/$piece" -Destination ".tmp-text-cargo-1227/registry" -Recurse -ErrorAction Stop
}
$env:CARGO_HOME = (Resolve-Path -LiteralPath .tmp-text-cargo-1227).Path
$env:CARGO_TARGET_DIR = Join-Path $env:CARGO_HOME 'target'
pwsh -NoProfile -File tools/test-todo-ui.ps1
```

## 实机仍待确认

在不同 DPI、窄窗口、多屏边缘与三种界面语言下复核视图截断、焦点、滚动、输入法和 Esc 层级。真实模型回复与时间推断、校对稿重选后的对照窗口、后台真实提醒与保存冲突、系统时区历史和夏令时规则、系统剪贴板所有权变化与 Shift 私密标记、外部应用划词和实际 DPI 浮条位置均需另验。离屏绘制和替身不证明上述实际环境已通过。
