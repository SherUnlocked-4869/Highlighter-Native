# 待办、剪贴板、译文核对与划词开发验证

2026-12-27 · Windows x64 · [合并记录](../progress.md#github-first-three-20261227)随总计划 `aed3ce4` 先行提交。以下六项已接入实际业务和界面。开发阶段在工作区做离线自动验证，未启动产品、访问用户历史、发出真实模型请求、写入系统剪贴板、安装或推送。这六项随后纳入 [0.9.4.9](../progress.md#github-setup-20261227)，实机待确认。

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

## 交叉复核后的增量

- T01 · `2176eed`。本机停服建议、直接创建待办时的日期解析、来文依据共用时钟排除规则。即便只在区间末尾写 AM、PM、a.m. 或 p.m.，也不按 24 小时本地时间解释。例「明天 3:00 至 5:00 PM，停服」，模型有效空清单不会生成凌晨停服任务，模型若建议 03:00 和 05:00，原文也不给出这两个分钟的依据。相对时间排除小数、数字分组、符号和组合时长的局部尾数。「1.5小时后」不会被当作 5 小时后。首次测试发现当前正则依赖没有 Unicode 大小写开关，已改成显式列举半角和全角字母并复验。
- T02 · `3107422`、`a732885`。分开发送依据和本次核对结果。合成用例中，原文 15、译文改成连续 33 位数字时显示未核对，再改成 150 即恢复缺 15、多 150 的提醒。恢复人工稿沿用它自己的依据。改掉校对内容或取消原选段会让旧依据失效，旧人工稿不能套用新译文的依据。支持数学负号和全角正负号，`−5 °C` 改成 `5℃`、`5℃` 改成 `5℉` 需要复核，`5°C` 和 `5℃` 等同。
- U03 · `4b497ef`。双击选中时间戳或拖选后，即使松手时选区未再移动，也会刷新选区操作。丢失松手事件后发现左键已放开，以及边缘滚动时窗口失焦，同样结束拖选并刷新。普通单元测试覆盖同一选区的结束状态及仅触发一次刷新的判据，实际指针与焦点仍待实机确认。
- T01、T03 · `fbd909e`。清理本轮 Clippy 指出的单元素切片复制、重复迭代转换和序号索引，保留末尾插入位置的空位标记。下列定向回归已包含这些修改。

## 离线验证

增量修复后定向回归通过宿主 72 项、界面 78 项、划词浮条 19 项，均无失败或忽略。过滤词 `comparison::` 和 `review::` 也命中已有图库比较与本地搜索预览。统计包含既有回归用例。开发中曾遇到并行修改图库和取色模块造成的暂时编译错误，待接口就绪后已复跑通过。

```powershell
cargo test --locked --offline -p highlighter-host --lib -- todo::recognize ai::todo::tests::notice_dates ai::todo::tests::outage_window ai::todo::tests::required_fields comparison:: surface::ocr::paragraphs surface::ocr::translate::tests todo::repeat todo::series todo::tests::recurring todo::tests::repeated todo::tests::weekday_gap todo::tests::skipping todo::alarm
cargo test --locked --offline -p highlighter-native --bin highlighter-native -- todo::import::view::tasks::timing todo::import::draft clipboard::merge clipboard::updates clipboard::sheet clipboard::task_transfer clipboard::interaction_a_ocr_copy clipboard::live_tools_ctrl_enter review:: clipboard::navigation
cargo test --locked --offline -p paste-lab --bin selection-toolbar -- model:: bar::paint::tests bar::ocr_preview_wraps bar::interaction_a_interrupted bar::a_guessed_address
```

- 宿主以 2032 年闰日、重复时刻、只给日期、明确 23:59、时区和停服片段核对 T01。T02 用合成回复验证识别 150、校对 15、正确译为 15、误译回 150、改成 16 后失败、恢复旧人工稿、重排及重复变量、旧消息读取。T06 在内存副本中比较真实完成和试算，覆盖月底回到 31 日、工作日、提前完成、无截止的提醒、已有后续、前置、非法间隔和越界。
- 界面用合成文本和受保护的临时原件验证 T03 的 70 KiB 后单字差异、CRLF/LF、NBSP、零宽空格、组合音标、家庭表情、增删方向、重复行、尾部截断、超限同文和原件损坏。U03 注入 UTC+08:00 和夏令时回拨规则，核对 2027 年 1 月 1 日凌晨 02:30、Unix 毫秒 `1798741800123` 保留 .123、负时间戳、系统失败、来源、策略、选区及原件身份变化。R05 使用实际浮条布局和离屏位图，核对不同缩放、OCR 区域、按下后移动及 Shift 变化。
- 独立 GPUI TestPlatform 全套待办 **90/90** 通过。含真实控件模拟的时间依据撤销与重复间隔试填、刷新和取消。第一次新测试误点仅在已有规则时可见的「重复」，改走首次设置路径后复跑通过。未打开可见产品窗口。该次完整复验早于时区缩写收紧和剪贴板键盘补强，相关定向回归随后执行。

### 剪贴板生产视图复验

T03、U03 · `c96055ee`。[剪贴板测试](../../apps/ui/src/clipboard/fixture.rs)在 GPUI TestPlatform 内挂载完整的 `Panel::new`，复用正式键位、焦点、鼠标和异步复制流程。仅注入合成文字、外观、来源策略、固定 UTC+08:00 和内存剪贴板。未启动监听、历史存档或外部粘贴。测试先补齐 GPUI 按钮需要的按键松开事件，再检查以下操作。**10 项通过，无失败或忽略**。

- 比较两条文本时，分别从第一条和第二条开始勾选，核对方向、交换、空白符、按 → 切到下一处差异、窄窗上下排列和宽窗左右排列。退出后保留勾选顺序，再退出恢复原记录和焦点。比较失焦或来源被排除时不能写出。
- 双击选中数字、Ctrl+A 全选会期、缺少时区时重新选择、切换秒与毫秒、跨年、只复制结果与 Ctrl+C 复制原选区均走实际控件。检查 Shift 私密标志、Ctrl+Enter、整条复制和粘贴保护，以及复制按下后改变焦点、修饰键、来源策略或收到其他新记录。以上中断都不改写预置的内存剪贴板。
- 首次在 380 × 420 窗口换算 `1798741800123` 时，原文首行下缘超出滚动区约 7 像素。[预览](../../apps/ui/src/clipboard/sheet.rs)现允许换算期间使用剩余列表高度。普通预览仍以列表高度的 62% 为上限。修复后，以滚动区和父列表的交集核对整行可见性，带「有新记录」提示条也通过。复制得到 `2027-01-01 周五 02:30:00.123 +08:00`。

生产目标的 `cargo check` 通过。普通配置的剪贴板定向测试 **25 项通过**，与前述界面 78 项有重叠。复跑前按下节准备可选 GPUI 缓存，在独立 PowerShell 进程执行，避免临时环境变量影响其他命令。

```powershell
cargo check --locked --offline -p highlighter-native --bin highlighter-native
$env:TEMP = (Resolve-Path -LiteralPath .tmp-text-cargo-1227).Path
$env:TMP = $env:TEMP
cargo test --locked --offline -p highlighter-native --bin highlighter-native -- clipboard::merge clipboard::updates clipboard::sheet clipboard::task_transfer clipboard::interaction_a_ocr_copy clipboard::live_tools_ctrl_enter clipboard::navigation --test-threads=1
$env:CARGO_HOME = (Resolve-Path -LiteralPath .tmp-text-cargo-1227).Path
$env:CARGO_TARGET_DIR = Join-Path $env:CARGO_HOME 'target'
pwsh -NoProfile -File tools/test-todo-ui.ps1 -Suite Clipboard
```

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

<a id="review-ui"></a>
## T02　段落核对交互复验

`93753887` · [离屏交互](../../apps/ui/src/review/fixture.rs)。在「忽略本次」按下和松开之间换入新译文，原先会连新警告一起忽略。现要求按下时的核对项和当前版本匹配。修复前 2 项通过、1 项失败，修复后 `tools/test-todo-ui.ps1 -Suite Review` 全部 3 项通过。

用 350 × 500、680 × 500、1080 × 730 三种视口，从 40 段中定位第 38 段，跳过已跳过和缺译段。忽略不发出编辑请求，仍能用 Ctrl+A 选中内容，随后更新译文会再次提示。另验编辑时收起导航，Ctrl+Enter 的保存请求收到回执才重新核对。这里的宿主回执、截图像素和译文均为合成输入。

## 录屏交叉复核的单独修复

V07 · `a69c4b3`、`38cee0c`。分轨不全时，点「仅用原混音试听这处切口」仅允许该切口两侧播放原混音。普通定位、拖动进度、调音量、静音、改画框和剪辑等均结束原试听，不自动续播整段，也不把该授权交给普通预览或导出。分析时、勾选后、应用前都检查草稿版本，拆分再撤销回原样也会让旧候选失效。

`cargo test --locked --offline -p highlighter-native --bin highlighter-native -- home::recording::` 在上述两次提交后通过 41 项，另 1 项图文步骤取帧测试需要 `HIGHLIGHTER_TEST_FFMPEG` 和本地编号视频，按既有配置忽略。该组不计入上面的三组定向结果。新测试覆盖试听授权和静音策略、切口跨越已剪区间、撤销回原值和修改分轨等，实际音频与异步交互仍需实机验证。

## 实机仍待确认

在不同 DPI、窄窗口、多屏边缘与三种界面语言下复核视图截断、焦点、滚动、输入法和 Esc 层级。真实模型回复与时间推断、校对稿重选后的对照窗口、后台真实提醒与保存冲突、系统时区历史和夏令时规则、系统剪贴板所有权变化与 Shift 私密标记、外部应用划词和实际 DPI 浮条位置均需另验。离屏绘制和替身不证明上述实际环境已通过。
