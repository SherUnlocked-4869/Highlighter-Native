# Highlighter Native

面向 Windows 11 x64 的 Highlighter 桌面应用，使用 Rust 和 GPUI 开发。

**0.1.0 · 阶段 A 技术样机，尚未通过整体验收。** 支持独立托盘、GPUI 消息列表、原生副屏截图贴图，以及受控输入与媒体实验。默认不注册热键，不导入旧版数据，不设置自启动。

[开发进度](docs/progress.md) · [三项工具同屏与最新改进](docs/benchmarks/tool-overlap.md) · [复制保护与贴图恢复](docs/benchmarks/tool-gestures.md) · [直接收录](docs/benchmarks/session-transfer.md) · [第五轮](docs/benchmarks/stage-a-round5.md) · [第四轮](docs/benchmarks/stage-a-round4.md) · [第三轮](docs/benchmarks/stage-a-round3.md) · [第二轮](docs/benchmarks/stage-a-round2.md) · [首轮](docs/benchmarks/stage-a.md)

[阅读重写方案与分阶段验收标准](docs/rust-rewrite-decision-2026-12-16.md)

## 先试用三项工具

**可自选目录的安装试用版 r2** 在本地 `dist/Highlighter-Native-Setup-0.1.0-r2-x64.exe`，旁边有同名 `.sha256`。适用于 Windows 11 x64，需 Microsoft Visual C++ v14 x64 运行库及扩展副屏。安装包未签名。保存所需内容并从托盘退出已有的 Native 便携版或安装版，再双击 r2。

**选择安装位置**。选完快捷方式，点「下一步」。在「安装到」框中输入完整路径或点「浏览」，核对最终目录后再安装。首次默认使用当前账户的 `%LOCALAPPDATA%\Programs\Highlighter Native`，后续默认上次安装位置。请选择可写的本地独立文件夹。变更位置需要在向导中确认，原有截图留在旧目录。只移除清单内的程序文件，不递归清理目录。

从开始菜单打开 Highlighter Native 即可在副屏看到工具菜单，已运行时也可右键托盘蓝底黄笔图标。没有扩展副屏时只提供连接提示与退出项。安装版不导入原版数据，卸载保留已保存的截图。详见[使用说明](docs/tools-guide.txt)。

最新开发构建入口为 `target/release/highlighter-host.exe`。宿主、`highlighter-native.exe` 和 `selection-toolbar.exe` 必须配套使用。第五版便携包 `dist/Highlighter-Native-0.1.0-tools5-win-x64.zip` 和包内说明仍对应 `24d53e2`，不含最近的直接复制识别文字、键盘导航、浮条布局与贴图操作保护。

**最新构建快捷操作**

- **以下三项改进在本地开发构建中，已交付的 r2 保持原样。** 剪贴板后台收到监听内容、划词原文或「收图」图片后，保留当前选中项和预览。点击「查看新项」或按 Ctrl+J 跳到当前筛选里最新收到的条目。删除当前项或在置顶分类中取消置顶后就近选择。
- 识字未结束时离开预览，回到同一张图再次请求识字可以复用在途结果。只切回图片不会自动接收旧结果。
- 正在写入 PNG、保存出错或收录回执迟到时，原截图保持可见。贴图太小放不下的提示可从托盘菜单查看。面板最小化后再打开会先请求恢复。如果此时切换输入目标，等待中的前台切换会取消。

**安装版 r2 也支持以下操作**

- 在可交互贴图上按 Ctrl+滚轮以鼠标为中心缩放，贴图有焦点时按 Ctrl+0 恢复 1:1。显示尺寸不改变复制、另存或识字的原始像素。
- 划词浮条收到原应用的重选、滚动或位置变化通知后自动收起。部分自绘控件不发送通知，点击时仍会复核选文。
- 剪贴板用 Tab 和 Shift+Tab 切换焦点。分类栏用左右键切换，向下进入结果。列表按 Home / End 跳到首尾，Page Up / Page Down 翻页，预览中可用同一组键滚动长文。搜索框和列表按 Enter 复制选中项，按钮用 Enter 或空格执行其标明的操作。Ctrl+F 回到搜索框。
- 图片预览识字成功后，点「复制文字」或按 Ctrl+T 直接复制识别结果，保留原图和当前预览。Ctrl+Shift+T 或按住 Shift 点「复制文字」可请求跳过历史。底部「复制」仍复制原图。需要独立文字条目时点「收录识别文字」。
- 截图未标注时可拖动八个手柄调整选区，Ctrl+拖动平移。F7 可隐藏工具和手柄。F8 进入文字模式，单击或拖动定位，Shift+单击另起一处。退格可整组删除组合字或表情，Ctrl+Z 一次恢复。黑色遮挡始终盖住文字和笔迹。
- 在截图或可交互贴图中按 Ctrl+Shift+I 只收图，不启动识字，保留当前窗口和面板里的其他预览。需要识字时按 Ctrl+Shift+O。
- 划词后点「查历史」，用单行选文搜索会话，替换已有搜索词并切回「全部」。不新增记录，不改系统剪贴板。再次划词后可直接再按 Ctrl+Shift+F8。浮条优先放在选区上方或下方，空间不足时尝试侧边或双排。仍会遮住选文时不显示。
- 面板 Ctrl+1 至 5 切换全部、文字、图片、文件和置顶。Ctrl+F 选中搜索词。可以按已缓存的识字结果找回图片。
- 面板按 Ctrl+Enter 复制并最小化，保留本次会话和原监听状态。确认目标窗口后自行按 Ctrl+V。可从托盘或已启用的 Ctrl+Shift+F9 返回。Esc 关闭面板仍会清空会话。

连接副屏，运行 `highlighter-host.exe`。**右键托盘图标**，菜单显示在副屏。快捷键默认关闭，可逐项启用，只在本次运行生效。保留 `--f1` 启动选项。退出时从托盘菜单选择「退出」。

| 入口 | 用法 |
|---|---|
| 副屏截图与贴图 · F1 | 拖动框选时显示放大镜。Ctrl+A 全屏，未标注时用方向键平移、Shift+方向键调大小，F6 重选。F2 画笔、F3 矩形、F4 箭头、F5 实心遮挡，直接输入文字。F7 显示或隐藏工具。Ctrl+Z / Y 撤销或重做，Ctrl+C 复制，Ctrl+S 保存 PNG 到程序旁的 `Screenshots`，Enter 固定贴图，Esc 关闭 |
| 划词 · Ctrl+Shift+F8 | 在副屏应用中选中文字后按快捷键，浮条提供计数、原文复制和单行复制。点「收录」将原文送入面板。没有可确认的非密码选区时不弹出。要求来源支持 Windows UI Automation |
| 剪贴板 · Ctrl+Shift+F9 | Ctrl+I 手动收录，Ctrl+Shift+H 启停记录。默认只收文字，Ctrl+Shift+M 切换是否收录图片和文件列表，切换后如需监听须重新开启。↑↓ 选择，Ctrl+P 预览，Enter 复制，Ctrl+D 切换置顶。Esc 先退出预览，再关窗。包含置顶在内的所有条目随窗口关闭而清除 |

**贴图穿透**。左键拖动时保留原始像素尺寸。右键在同一张贴图上按下和松开以开启鼠标穿透，失焦或丢失鼠标捕获时取消。可为多张贴图分别开启。按 Ctrl+Shift+F10 或点托盘「恢复贴图鼠标操作」一起恢复。恢复键冲突时不会开启穿透。

**识别截图文字**。点「收录识字」或在截图和可交互贴图中按 Ctrl+Shift+O，面板会预览带标注的选区并复用结果或启动本机识字。会话内最多缓存 256 KiB 识字文本，空间不足时结果仅在当前预览中可用。点「收录识别文字」另存文字，原图保留。若原窗口已隐藏，点托盘「返回截图或贴图」或按已启用的 F1 恢复。

**切换预览**。在最新构建中，按 ↑↓ 翻看图片时先显示缩略图。上一张仍在识别时，当前图也能点「本机识字」。显示「等待识别…」表示请求已排队，切到别处就取消排队。置顶当前图会保留预览和识别结果。

**直接收录**。划词原文和截图共用托盘启动的面板，无须启用监听或图片模式，不改系统剪贴板。面板忙、当前分类或搜索不匹配、容量不足时会拒收，旧条目保留。若未收到回执请先查看面板。文件列表仍只记录路径，不访问文件。

需请求跳过历史时，可在截图、贴图或剪贴板面板按 Ctrl+Shift+C，也可按住 Shift 点击三个工具的复制按钮。排除标记失败时不会降级为普通复制，原剪贴板可能已经清空。其他程序仍可能读取或保存复制内容。详见[操作说明](docs/tools-guide.txt)。

复制会覆盖系统剪贴板。记录功能不能识别所有敏感文本，请仅用脱敏内容试用，勿与旧版同时监听。工具没有向其他应用自动粘贴的功能。仅构建三项工具可用以下命令。

```powershell
cargo build --release --locked -p highlighter-host -p highlighter-native -p paste-lab --bin highlighter-host --bin highlighter-native --bin selection-toolbar
```

需要生成新版本安装包时，在上述三个 release 程序构建后运行 `pwsh -NoProfile -File tools/setup/build.ps1`。使用 PowerShell 7.2+、本机 Cargo 依赖、NSIS 3 和 7-Zip。可通过 `-Makensis` 和 `-SevenZip` 指定程序路径。脚本离线收集依赖声明，解包核对七个文件并输出 Setup 和 SHA-256，拒绝覆盖已有同名产物。脚本不会安装程序。

## 本地运行

准备 Windows 11 x64、Rustup、Visual Studio 的 C++ 桌面开发工具和 Windows SDK。仓库通过 `rust-toolchain.toml` 选择 Rust 1.100.1 MSVC，`Cargo.lock` 锁定依赖。首次构建会下载工具链和依赖。

```powershell
cargo build --workspace --locked
cargo run --locked -- --version
cargo run --locked -- --secondary
```

`--version` 输出版本后退出。`--secondary` 将验证窗口放在副屏，找不到副屏时退出。使用 Tab 和 Shift+Tab 切换焦点，空格切换布局。字号为 12–22，Enter 保存，Esc 取消。列表使用 10,000 条合成记录，Shift 点击或 Shift + ↑↓ 连选整条消息。主动按 Ctrl+C 会覆盖系统剪贴板。

在消息正文上按住左键拖动，允许跨消息选择部分文字。拖过列表边沿时自动滚动。空搜索框和长输入均保留输入法定位接口。真实中文候选窗尚待验收。

## 运行阶段 A 样机

历史第五轮便携包为 `dist/Highlighter-Native-0.1.0-stage-a5-win-x64.zip`，保留独立验证程序，不含上述新增入口。样机未签名，不替换原版。

从仓库根目录运行。先构建完整工作区，让同目录下的宿主能找到界面程序。关闭已运行的验证宿主后再切换进程模式。

```powershell
cargo build --workspace --release --locked
.\target\release\highlighter-host.exe
```

双击托盘图标打开副屏示例界面。右键菜单可打开工具或退出。`highlighter-host.exe --warm` 让单独的示例界面进程在关窗后保留 60 秒。`highlighter-native.exe --embedded` 可体验同进程延迟建窗。剪贴板面板始终单独运行。热键冲突见图标和菜单提示，测试环境应避免与旧版同时接管热键。

可选实验 `highlighter-host.exe --warm --trim-gpu` 在关窗 2 秒后释放图形会话，进程继续保温。下次重开需重新创建设备。[副屏实测](docs/benchmarks/warm-graphics.md)显示空闲占用降低，恢复更慢，默认不开启。

保温模式另可加 `--no-transitions` 仅关闭该 GPUI 窗口的 DWM 过渡。诊断入口为 `present-probe.exe --warm-no-transitions`。

截图时拖动选区，再拖动画线或输入文字，按回车固定为贴图。左键拖动贴图，右键开启穿透，Ctrl+Shift+F10 恢复。恢复键占用时不开启穿透。前台 Ctrl+C 覆盖系统剪贴板，Esc 关闭。仅在脱敏桌面操作。

### 独立实验

**当前开发限制见[交接文档](docs/handoff.md)**。单项测试含准备和清理最多 300 秒，已有有效记录禁止重复测试。下表中超过上限的入口仅保留历史说明，不启动。

| release 目录程序 | 作用 |
|---|---|
| `ui-probe.exe` | 只向自有副屏窗口投递“中文”，保存临时截图到 `.tmp-ui/` |
| `highlighter-host.exe --surface-smoke` | 副屏框选、标注、贴图、销毁检查。改用 `--surface-stress` 连续执行 100 次 |
| `highlighter-host.exe --surface-recovery` | 预热 5 次、正式 100 次、空闲 600 秒。另用 `--pin-lab` 同屏验证十张贴图和穿透命中 |
| `hl-bench.exe warm-cycles` | 三轮共 100 次热重开，末轮关窗等待 61 秒。用 `observe PID 秒数 [.tmp-目录]` 只读采样已隔离的进程树和指定测试目录 |
| `hl-bench.exe soak` | 独立无热键托盘宿主采样 8 小时，在当前工作目录新建 tray-时间戳.csv 和 .txt。请在独立证据目录运行，`soak-smoke` 缩短为 3 秒，不能计为长稳通过 |
| `hl-bench.exe audit-soak <文件.csv>` | 只读检查相邻同名 .txt 的退出状态、每秒样本完整性及 10 分钟分组。未结束会返回失败。趋势需单独判读 |
| `paste-lab.exe --smoke` | 双输入目标及并行 Windows OCR。去掉参数可手动选择目标后双击列表或点击示例浮条 |
| `paste-lab.exe --overlap` | 逐次确认受控编辑框回读后 OCR 请求是否仍在途。独立的 `--selection --smoke` 检查划词浮条，省略 --smoke 可在两个测试框中手动选词 |
| `clipboard-probe.exe` | 独立非交互窗口站的 WM_PASTE 验证。隔离失败直接退出，本机创建被拒绝 |
| `highlighter-native.exe --secondary --clipboard --clipboard-isolated-edit` | 只在隔离条件发生实质变化后使用。需 `input-probe` 构建和同目录的新版 `clipboard-probe.exe`。按已选条目编号读取固定样本，在 OCR 期间投递至新窗口站内的自有 EDIT，必须取得回执和子进程成功退出证据。当前仅完成开发编译，勿在原环境执行 |
| `clipboard-probe.exe --memory-overlap` | [三种格式与异步 OCR 并行](docs/benchmarks/clipboard-memory-overlap.md)。仅向自有消息窗口发送内存样本，不访问系统剪贴板 |
| `hl-recorder.exe --short` | 录制自有副屏图卡与合成音轨。另有 `--interrupt` 和 `--ten-minutes`，输出位于新建的 `.tmp-record-*/` |
| `hl-recorder.exe --wgc-window` | WGC 录制自有窗口 4 秒，`--wgc-ten-minutes` 录制 600 秒。逐帧校验解码后编号，音轨为合成信号 |
| `hl-recorder.exe --wgc-region` | 仅在脱敏副屏运行。WGC 接收整个副屏，在显卡上裁剪图卡区域，画面与图卡逐像素核对后才送入编码器。图卡被挡住可能超时 |
| `hl-recorder.exe --replay <文件>` | 副屏静音回放。用 `--sync <文件> <整秒数>` 核对合成音轨和闪光 |
| `audio-probe.exe --loopback` | WASAPI 两秒包统计。`--loopback-and-mic` 同时打开麦克风。两种统计模式均不读取样本内容 |
| `environment.exe` | 输出脱敏的系统、处理器、显卡、驱动、屏幕与电源信息 |
| `hl-bench.exe warm-boundary` | 33 组并发唤醒与缩短保温期限的边界实验 |
| `present-probe.exe --series` | 比较 GPUI 消息计数区域实际像素。三轮 30 个新进程及 100 次热操作 |
| `present-probe.exe --warm-graphics` | 在同一副屏 UI 进程比较快速重开和回收显存后重开的窗口与筛选像素。同目录需有 hl-bench、宿主和 UI |
| `present-probe.exe --surface-series` | 只向自有窗口发消息，副屏完成 100 次截图、标注、贴图与搜索恢复，未占用 F1 |
| `highlighter-host.exe --surface-edges` | 检查副屏各边界、首笔、中文字形与复制前的 DIB，不发布到剪贴板 |
| `paste-lab.exe --uia` | 自有子进程的 UI Automation 选区、原生浮条及受控编辑框回执 |
| `clipboard-probe.exe --memory` | 进程内文本、图片、文件列表 WM_PASTE 回执。`--diagnose` 仅检查能否新建独立窗口站 |
| `ocr-bench.exe --cold` | Windows OCR 首次初始化与识别。另用 `--round 1`、`--round 2`、`--round 3` 分轮复测 |
| `ocr-bench.exe --segments` | 无窗口核对[单行七段数字](docs/benchmarks/ocr-seven-segment.md)和普通文字反例。独立几何判读，无需启用 Windows OCR |
| `hl-recorder.exe --wgc-display` | 4 秒覆盖整个副屏的非激活图卡，逐像素匹配后才送入编码器。仅在脱敏副屏运行 |
| `hl-recorder.exe --wgc-interrupt` | 强停编码器并检查恢复。另用 `--disk-fault` 模拟写满，或从原工作目录用 `--recover .tmp-record-<PID>\capture.webm` 单独恢复 |
| `motion-lab.exe --short` | 仅捕获副屏自有 1080×1920 窗口，旋转为 1080p60，合成音轨，1 秒预热加 10 秒计量。另有 `--rate 5/16/24/30/60`（任选其一）或 `--software` |
| `motion-lab.exe --preview` | [并行实时预览](docs/benchmarks/motion/live-preview.md)。同样的 10 秒录制，副屏图卡下方需额外留出 192 像素，320×180 预览每秒最多 15 帧 |
| `motion-lab.exe --30m` | 在独立证据目录运行，创建 motion-PID 子目录。`--2h` 需额外预留磁盘和解码时间。等 result.txt 末尾成功后才可用 `--audit motion-PID` 只读复核 |
| `motion-lab.exe --inspect-prefix motion-PID` | [仅检查已失败的录制](docs/benchmarks/motion/failed-prefix.md)。只读取日志、完整 WebM 数据块和包数，保留原件及失败判定 |
| `motion-lab.exe --recover-prefix motion-PID dist/partial-PID.webm` | [恢复动态录制副本](docs/benchmarks/motion/recovered-prefix.md)。仅接收已失败图卡目录，目标必须在该目录外、尚不存在且与工作目录同卷。需要 FFmpeg、ffprobe 和硬链接支持 |
| `motion-lab.exe --replay-prefix dist/partial-PID.webm 1280` | 从第 1,280 秒起在副屏静音回放最多 3 秒。仅用于工作目录或其 dist 下可信的 `partial-*.webm` 动态图卡副本。秒数取 1–7200，0 至 1 秒为预热 |
| `audio-probe.exe --av-fixture` | 无需音频设备，用图卡和合成信号测试 10 次暂停及 4 种音轨组合 |

**仅在明确要使用实际音频设备时**，`audio-probe.exe --mix-volatile` 和 `--av-volatile` 会读取系统回环与麦克风。两者都在内存中处理声音，不保存或回放真实音频。后者另生成无声的测试图卡视频。实机录音的语义和物理同步需单独确认。

录制和回放需 PATH 中的 FFmpeg 与 ffprobe，本机验证使用 8.1.1。以上工具只供开发验证。独立性能测量步骤和局限见实测报告。

## 本地检查

界面诊断需另行构建，普通构建不包含探针。运行输入探针时检查输出包含 `passed,checks=24`。帧时探针保持窗口不激活，另加 `--uncapped-probe` 可测关闭非活动窗口限帧的诊断组。

```powershell
cargo build --locked --release -p highlighter-native --features input-probe,frame-probe
.\target\release\highlighter-native.exe --secondary --input-probe | Out-String
.\target\release\highlighter-native.exe --secondary --ime-probe | Out-String
.\target\release\highlighter-native.exe --secondary --selection-probe | Out-String
.\target\release\highlighter-native.exe --secondary --frame-probe | Out-String
```

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --locked
```

## 目录

- [apps/host](apps/host)、[apps/ui](apps/ui)、[apps/recorder](apps/recorder) 包含托盘、界面和录制样机。
- [crates/platform-win](crates/platform-win) 提供显示器、版本门槛与宿主探测。
- [tools](tools) 与 [tests/fixtures](tests/fixtures) 提供采样、受控投递和隔离场景。
- [docs](docs) 保存设计决策与验收计划。

原项目的源码和 Git 历史保留在原仓库。
