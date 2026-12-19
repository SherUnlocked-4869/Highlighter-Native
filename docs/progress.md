# 开发进度 · Windows 11 x64

<a id="review-batch-b-20261219"></a>
## 2026-12-19 · 0.9.3 评审优化第二批，源码已完成，未打包

**范围**　按[开发计划 B 批](review-optimization-plan.md#batch-b)完成 B1–B3，从 `3305bda` 到 `06af49a`。本轮无新增用户实机反馈。只做本地开发、编译检查与隔离测试，未启动应用、安装、制包或推送。未进入第三批。[18:00 安装包](#capture-regressions-setup-20261219)不含 A、B 批改动。

### B1 · 主窗设置按版本刷新

- `8e11f3f`、`04ee7d9`、`279715d`。[宿主](../apps/host/src/home/snapshot.rs)校验主窗来源后按需发布整组状态位、划词设置和 26 个快捷键。每次变化替换当前映射，主窗只以只读权限打开。修订号包含进程身份和随机标识，宿主重启后重新读取。一次性页面跳转仍独立取用。
- [界面](../apps/ui/src/home/refresh.rs)保留最近有效值，每个主窗只执行一次后台读取，合并期间到达的请求。相同版本不读取载荷，仅在键值改变时生成名称。保存新设置和开始录入使旧响应失效。超时后间隔 400 ms 重试一次，仍失败时保留偏好，后续激活可恢复。剪贴板容量也随页面在后台查询。

### B2 · 搜索图片预览

- `0f02589`。[输入](../apps/host/src/local_search.rs#L1358)上限 24 MiB，读取时核对长度。所有图片在后台按[尺寸与解码预算](../apps/ui/src/local_search/preview/image.rs)判定。单边最多 16,384 像素，最多 16,777,216 像素，单份解码输出最多 64 MiB。按窗口可用空间及缩放生成单边至多 2,048 像素的显示图。常规位图可先在预算内解码再缩小，64 MiB 不代表进程总内存上限。
- GIF 和动态 WebP 另限帧数、累计解码量和保留像素。SVG 禁用外部加载，含独立图像、图案填充或超出图层预算时回退到文件信息。AVIF 直接从已读取的内存流调用系统 WIC。[预览队列](../apps/ui/src/local_search/preview.rs)只允许一个正在执行的任务和一个可被替换的请求。取消后等待当前同步解码退出才启动下一项。切图或关闭会释放旧图，迟到结果不能替换新图，解码后不保留编码载荷。

### B3 · 录屏状态与项目操作

- `38e3da3`、`b79b048`、`06af49a`。[主窗通知](../apps/ui/src/home.rs#L472)联动桌面工具和[工作台](../apps/ui/src/home/recording/status_sync.rs)。明确的暂停、继续命令避免迟到点击反转状态。进入页面、恢复可见、宿主重连和恢复结束时补查。只保留一个状态读取，起停阶段每 500 ms、录制或恢复期间每秒、暂停时每 2 秒校准。隐藏即停，正常空闲时无定时查询。超时按 0.5、1、2 秒退避，若最后仍在录制或恢复则延至 5 秒，空闲时停止重试。恢复完成、失败、待补和冲突分别保留。
- `2d4242c`、`aa11608`、`06af49a`。[项目操作](../apps/ui/src/home/recording/projects.rs)按项目 ID 串行，最多同时处理 4 个项目。持锁后核对项目、路径和录制会话，草稿另核对上次提交和本地编辑版本。[预览](../apps/ui/src/home/recording/preview.rs)在后台启动和回收播放会话，连续定位保留最新请求。编辑时后台保存，未保存的切页请求会被拦下，保存后可再次切页。保存失败时可重试或明确放弃。关闭、离页和重新打开时忽略失效响应。
- [删除素材](../apps/host/src/recording/projects/deletion.rs)保留确认，进行中暂缓离页与关闭。逐项核对原片、系统声音和麦克风。部分失败时列出未删除文件，同一窗口内跨页保留清单。原片已删除后重试不会删除新出现的同名视频。全部删除后再更新索引，索引失败单独提示。待补分轨需先恢复。

### 验证结果和限制

| 检查 | 结果 |
|---|---|
| `cargo check --workspace --offline --locked` | 通过 |
| 宿主库定向测试 | 36 项通过，含设置快照 4、本地搜索 6、录屏及设置 26 |
| 主界面二进制定向单元测试 | 28 项通过，含设置刷新 3、桌面录屏按钮 1、预览 8、录屏工作台 16 |

合计 64 项通过，所选用例无失败或跳过。宿主使用 `highlighter-host --lib`，过滤 `home::snapshot::`、`local_search::`、`recording::`，指定 `HIGHLIGHTER_TEST_FFMPEG` 为 FFmpeg 8.1.1 后包含两项需显式启用的合成音视频复测。界面使用 `highlighter-native --bin highlighter-native`，过滤 `home::refresh::`、`home::chrome::`、`home::recording::`、`local_search::`。并行开发期间曾遇到中间模块未接完、窗口句柄类型冲突及测试程序占用，修正后已对集成源码复测。

[合成对照与原始采样摘要](benchmarks/review-batch-b-20261219.md)记录 50 次设置刷新、50 次同图预览、AVIF、超限 PNG 和独立锁冲突。显示第 50 张图时测试进程 Private Bytes 从约 10.5 MiB 降至 3.1 MiB，释放后 60 秒新版比旧版高 128 KiB。未测真实窗口、GPU、整棵进程树和 P50/P95。托盘单击与定位、快捷键录入、搜索分页与文件操作、工作台输入滚动、录屏联动和实际关闭重开均待实机确认。

<a id="review-batch-a-20261219"></a>
## 2026-12-19 · 0.9.3 评审优化第一批，源码已完成，未打包

**范围**　用户要求按[评审计划 A 批](review-optimization-plan.md#batch-a)开发并更新交接，暂时不要打包。起点 `6f1fa59`，程序源码截至 `af3b20b`。本轮没有新增用户实机反馈。下列结果来自合成样本和编译检查。未进入 B 批，未运行应用、安装、制包或推送。[18:00 的旧包](#capture-regressions-setup-20261219)不含本轮改动。

### A1 · 保住分轨和静音设置

- `997b4f4`、`9878f8e`、`6024ff2`、`f8dc0a6`、`c0faee1`、`af3b20b`。[保存与选轨](../apps/host/src/recording/tracks.rs)区分采集成功的来源、成片实际混音、已保存 WAV 及用户编辑。分轨在单独的会话目录内写临时文件，校验格式、长度和帧对齐后再发布。同名已有副本仅在内容一致时复用。复制失败保留原始素材，项目登记失败原因和待保存的分轨字节数，可由恢复入口重试。
- [编辑器](../apps/ui/src/home/recording/audio.rs)打开项目时检查轨道，播放和导出在选择输入前再次检查。旧项目即使有时长，缺少音频信息或恢复结果不确定时也会按需探测。缺轨且无单轨编辑时提示改用原片混音。已静音某轨或调过增益时需明确同意，预览的允许不会授权导出。全静音、无声视频和 GIF 不引入声音。用户自行移走 WAV 后可放回原路径重新检查，原件已丢失时无法从混音重建独立分轨。
- **合成对照**　用 440 Hz 与 1,000 Hz 两路测试音生成双轨混音 MP4，仅保留系统 WAV。按旧参数生成的预览 PCM 与导出 MP4 中，1,000 Hz 振幅从原片约 0.088 降至接近 0。[FFmpeg 回归测试](../apps/host/src/recording/projects/audio_tests.rs)使用宿主的输入选择、混音滤镜及导出函数核对频率和增益，覆盖单轨、双轨、仅一条保存失败、主动静音、确认混音、修复、导出前丢轨、无声 MP4 与 GIF。预览核对解码后的 PCM，未打开扬声器或做实机试听。

### A2 · 剪贴板记录隔离和重试

- `22538b2`。[主索引](../apps/host/src/settings/data/clipboard_index.rs)可信时，[启动加载](../apps/ui/src/clipboard/history/archive.rs#L407)与[延迟读取](../apps/ui/src/clipboard/history/archive/recovery.rs)均可隔离单条异常。保留原编号、时间、置顶信息与原件，隔离项不占普通条目配额。面板显示可用数、异常数和[重试入口](../apps/ui/src/clipboard/inbox.rs#L191)。索引或目录整体不可用时保留原库并进入仅内存状态，重试成功后本次仅内存记录不自动写入旧库。
- **兼容与回退**　隔离标志与有效条目一起加密并原子替换。无隔离项写 `HLNCLP01`，有隔离项写 `HLNCLP02`。旧程序不能读取 V2，回退前应在新版恢复所有可修复条目并确认 V1 已重新写入，无法修复时先保全整库，不要手动删除隔离原件或改写索引头。[备份与迁移](../apps/host/src/settings/data/backup/files.rs#L72)包含索引引用的隔离原件，缺失时明确中止。损坏的缩略图或摘要可回读原件，若旧版仅存于 `sources.bin` 的来源信息损坏则只能显示未知来源。
- **合成对照**　[1,000 条样本](../apps/ui/src/clipboard/history/archive/tests.rs#L51)中有 3 条原件异常。首次取用后 997 条可用，新增并重新加载后 998 条，恢复原件并重试后 1,001 条，无重复。另覆盖单条占用、缓存损坏、写入中断、主索引不可用、容量淘汰、孤立文件编号避让和隔离原件备份恢复。

### A3 · 已发布成片只补未完成步骤

- `3190c3c`、`c0faee1`。[录屏收尾与恢复](../apps/host/src/recording/publication.rs)共用 `publication-v1.json`。首次恢复前记录会话、输入身份及目标，发布前保存已生成文件的身份。重试时核对卷、文件 ID、长度和写入时间，能证明归属才继续[登记项目](../apps/host/src/recording/projects.rs#L559)或写入完成标记。遇到同名外部文件时不覆盖，不另选后缀重复发布。项目登记按会话去重，补标记时保留用户后来改的名称和编辑记录。
- [工作台](../apps/ui/src/home/recording/recovery.rs)区分成功、失败、待补和冲突，保留打开目录和重试入口。旧 `.recording`、`.recovery`、MP4、WebM 和 `recovered.txt` 继续识别。已标记会话跳过。恢复保留中断素材，修复未写完的 WAV 头只操作副本。旧会话没有发布记录且没有完成标记时，不能凭同名文件认定它已恢复。
- **故障验证**　[恢复测试](../apps/host/src/recording/publication/tests.rs)覆盖发布前后中断、登记返回锁占用、索引不可读、完成标记写入失败、重复重试、同名冲突、源文件更换，以及合成 MP4 和旧 WebM 带未完成 WAV 头的恢复。初测发现同名文件移除后，Windows 可在重命名时改变创建时间，已修复误判并复测。验证了重试后只有一个项目、一条恢复记录和一份有效成片，未覆盖无关文件。磁盘满和拒写使用合成 I/O 错误，未实际占满磁盘或改动权限。

### 验证与未确认项

| 检查 | 本轮结果 |
|---|---|
| `cargo check --workspace --offline --locked --message-format short` | 通过 |
| `cargo test --locked --offline -p highlighter-host --lib --message-format short -- --include-ignored recording:: clipboard_backup_restores` | 22 项通过，0 失败。测试进程的 `HIGHLIGHTER_TEST_FFMPEG` 指向本机 FFmpeg 8.1.1，包含 2 项需显式启用的合成媒体测试 |
| `cargo test --locked --offline -p highlighter-native --bin highlighter-native --message-format short -- recording:: clipboard:: --quiet` | 36 项通过，0 失败 |

合计 58 项定向测试通过，未跑全仓测试或 CI。未读取用户剪贴板原件、未调用实机采集设备。实际录制与回放、保存目录权限变化、重启后工作台重试、剪贴板面板显示和真实旧库兼容仍待用户确认。需要交付时再按指令制包，由用户自行安装。

<a id="capture-regressions-setup-20261219"></a>
## 2026-12-19 18:00 · 截图调色板和标注修复版 0.9.3 Windows x64 Setup

- [安装包](../dist/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · 2026-12-19 18:00:46 · 34,687,368 字节，文件版本 0.9.3.0，未签名。校验值 `e973c1dce53ec6a13298ae4d167c0a63a6a7de2543f1352e3a2a4d0d9fa6716c`。
- 基于 `d6c7265`，含[调色板](#capture-palette-20261219)和[标注修复](#capture-regressions-20261219)，保留三种笔头预览和手动选择安装目录。16:46 旧包和校验文件已核验并归档至 `dist/history/0.9.3-c5efaa5/`。
- 锁定依赖离线构建 Release。宿主和主程序重新编译，划词工具栏、设备电量读取器和独立 OCR 沿用 Cargo 确认的最新产物。`pwsh -NoProfile -File tools/setup/build.ps1 -VerifyPayload` 解包核对 16 项文件哈希通过。再次解包确认 5 个 x64 程序与 Release 产物一致，宿主和主程序均与上一版不同，使用说明、电量读取器源码包 142 项内容及成品校验文件核对通过。
- 本轮未重跑单测、安装、启动或推送。调色板、文字拖动、重做序号后输入和小窗口布局待实机确认。

<a id="capture-regressions-20261219"></a>
## 2026-12-19 17:39 · 截图标注修复与基线更新

针对[笔头预览开发前已复现的 5 项失败](#brush-cursor-20261219)，已在 0.9.3 源码中更新 5 项旧用例，新增 5 项回归测试。另发现的交互问题来自合成画布验证，尚待用户实机确认。

- `8988c39` 用文字工具拖动时保留鼠标在文字框内的相对位置，按整行尺寸限制位置，已贴边时继续向外拖动不新增撤销记录。新建文字从空内容开始，撤销和重做只从文字对象恢复输入内容。更新了 Unicode 输入分支、文字定位、遮挡和贴图合成测试。在修复前的 `f7200e3` 上，两个新增用例分别复现了鼠标向右下各移动 1 像素时文字右移 6 像素、下移 7 像素，以及重做序号后输入「好」得到「1好」。修复后均通过。
- `008fe02` 为「本次不存历史」预留位置。空间不足时把工具和选项收进「更多」，必要时仅缩小工具栏控件，保留贴图、保存、复制等输出按钮。命中测试按当前选中对象、取色器开关和实际布局取坐标。新增测试覆盖 4 个窗口尺寸、4 档 DPI、2 种取色器状态、7 种工具，共 224 组布局，含 320×100 和 320×160。
- `8a1443a` 保留现有贴图交互。测试要求右键松开不自动穿透，明确选择「开启」后才启用，并覆盖取消、恢复及异常回滚。缩放覆盖常规 20%～300% 范围、工作区限制、6 档步进、普通贴图左上角和实时贴图鼠标锚点。
- `cargo check --locked --offline -p highlighter-host --all-targets` 通过。`cargo test --locked --offline -p highlighter-host --lib -- --test-threads=1` 结果为 98 项通过、0 项失败、2 项按原标记跳过（副屏实机手势、由父测试调用的子进程入口）。单独运行 `surface::` 为 37 项通过、0 项失败、1 项跳过。`git diff --check` 通过，保留 `pin.rs` 既有的 5 处格式差异。
- 未制包、安装、启动或推送。待用户确认文字工具拖动至选区四角、序号撤销重做后输入、小窗口工具栏和历史开关的实际操作。

<a id="capture-palette-20261219"></a>
## 2026-12-19 17:14 · 截图标注调色板

用户反馈「颜色」只有几个下拉选项。原工具栏用系统菜单列出七个颜色名和色值。`8ed8bbc` 已在 0.9.3 源码中改为[工具栏调色板](../apps/host/src/surface/editor/toolbar/palette.rs)，并更新[使用说明](tools-guide.txt)。参考 [Flameshot 的快捷选色](https://github.com/flameshot-org/flameshot/blob/b7919345ab5bc48651cbd5a5b6acc525f298ec5d/src/widgets/capture/colorpicker.cpp)与 [ShareX 编辑器的 HSV 调色和预览](https://github.com/ShareX/ShareX/blob/9a806cad31da045b8d474f406a2ddc20280a86df/ShareX.ImageEditor/Presentation/Controls/ColorPickerPanel.axaml)，沿用现有深色工具栏和左键入口。

![截图工具栏局部，125% 缩放，合成底图离屏绘制](benchmarks/capture-palette.png)

- 原七色都在两排共 16 个色块中。单击直接应用，方向键选择后按 Enter 确认。自定义色可拖动色相条和渐变区，或在色值框输入、粘贴六位 HEX。点「确定」或按 Enter 应用。Esc、右键、点外部或失焦取消。旁边的「取色」仍从原图读取像素。
- 拖动只更新面板预览，确认后沿用原有工具偏好和标注撤销记录。渐变缓存与字体随面板释放。贴图和历史重标窗口将面板纳入可见区域，关闭后恢复。双击选色的第二次点击不会再传给画布复制。
- `cargo check --locked --offline -p highlighter-host --all-targets` 通过。`cargo test --locked --offline -p highlighter-host --lib -- surface::editor::toolbar::palette surface::editor::brush_cursor surface::resize::` 通过 12 项，包含 7 项新测试。覆盖颜色通道、HEX 校验、边缘和窄屏布局、点击与取消、撤销重做、历史恢复、实际绘制色值和导出隔离。另用合成底图查看 100%、125%、150%、200% 离屏渲染。未读取真实剪贴板，未重跑截图全套测试，前次记录的 5 项基线失败未处理。
- 未启动应用、安装、制包或推送。16:46 的 0.9.3 Setup 保持原样。待用户实机确认混合缩放下的定位、拖动手感、粘贴色值和贴图重标操作。

<a id="brush-cursor-setup-20261219"></a>
## 2026-12-19 16:46 · 截图笔头预览版 0.9.3 Windows x64 Setup

- [安装包](../dist/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · 2026-12-19 16:46:38 · 34,677,260 字节，未签名，文件版本 0.9.3.0。校验值 `904eda8ef4f618dafdb51a20c47a54d89984c899b4d3303ad730dc41d4460b8b`。
- 基于 `c5efaa5`，包含 `06ba3ee` 的[三种笔头预览](#brush-cursor-20261219)。锁定依赖离线构建 Release，宿主与主程序重新编译，划词工具栏、电量读取器和独立 OCR 沿用 Cargo 确认的最新产物。16:14 旧包和校验文件已核对并归档至 `dist/history/0.9.3-e6f6d32/`。
- `pwsh -NoProfile -File tools/setup/build.ps1 -VerifyPayload` 解包核对 16 项文件哈希通过。另核对包内 5 个 x64 程序与 Release 产物逐字节一致，宿主、主程序均与上一包不同。使用说明包含笔头预览，电量读取器源码包 142 项内容及安装包摘要核对通过。
- 保留自选安装目录。本轮未重跑测试、安装、启动或推送。此前记录的 5 项基线失败未处理，实机显示与操作待用户确认。

<a id="brush-cursor-20261219"></a>
## 2026-12-19 16:43 · 截图标注笔头预览

用户反馈选择粗细后仍看到相同的十字光标，落笔前无法判断线宽。原先绘图区在排除控件和调整选区操作后统一使用十字。`06ba3ee` 已在 0.9.3 源码中为画笔、高亮和马赛克增加[原生光标](../apps/host/src/surface/editor/brush_cursor.rs)，更新了[使用说明](tools-guide.txt)。未推送、制包、安装或启动应用。16:14 的安装包保持原样。

- 细笔显示色点和两侧定位弧线，粗笔显示彩色空心圆。高亮按当前颜色和透明度预览，落笔后只留轮廓，避免重复叠色。马赛克仅显示覆盖轮廓。黑白描边位于笔宽之外。
- 复用绘图时的笔宽计算，重标按原图与显示尺寸的比例换算。每个编辑器最多缓存两个光标，创建失败回退十字，关闭或转为贴图时释放。指针预览独立于截图合成和「截图带光标」选项。
- `cargo check --locked --offline -p highlighter-host --all-targets` 通过。定向测试 `cargo test --locked --offline -p highlighter-host --lib -- surface::editor::brush_cursor surface::resize::` 通过 5 项。离屏合成测试发现并修正了高亮预览重复预乘透明度导致的偏暗，修正后原生光标与实际高亮笔迹的中心颜色逐通道相差不超过 1。另覆盖三种工具的三档笔宽、缩放、光标热点、缓存释放、选区操作和输出像素。
- 截图模块 `surface::` 共 20 项通过、5 项失败、1 项实机手势测试跳过。在独立工作树用改动前的 `e2d77d5` 对照，16 项通过、同样 5 项失败、1 项跳过。相同断言分别位于 `capture_probe.rs:134`、`editor_tests.rs:73/159`、`pin.rs:527`、`zoom.rs:408`。本次未修改这些行为或测试。临时工作树已移除。`git diff --check` 通过，`surface.rs` 的 4 处既有格式差异保留。
- 待实机确认在浅色、深色和混合背景上切换粗细和颜色时能否辨清落点，滚轮调宽与 F2 切笔能否立即更新静止光标，以及缩放贴图和历史截图重新标注时预览是否贴合笔迹。

<a id="source-reduction-setup-20261219"></a>
## 2026-12-19 16:14 · 精简版 0.9.3 x64 Setup 已制包

- [安装包](../dist/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · **2026-12-19 16:14:33** · 34,655,840 字节，未签名，ProductVersion 0.9.3 / FileVersion 0.9.3.0。SHA-256 `be7eb2c3fa006d36d1da279f27c4e1970dc4fc474a23874ecfc913ea604dcde8`。
- 从 `e6f6d32` 锁定依赖离线构建 Release，包含截至 `5876c3f` 的[代码删减](#source-reduction-20261219)。解包比对确认 5 个 x64 程序与 Release 产物逐字节一致。相较 14:18 旧包，宿主、主界面和电量读取器已更新，划词工具栏与独立 OCR 未变。
- `pwsh -NoProfile -File tools/setup/build.ps1 -VerifyPayload` 核对 16 项载荷哈希通过。第三方声明覆盖 294 个 crate、214 份去重文本。另核对 `battery-source.zip` 的 142 项内容，含独立清单和锁文件。旧安装包及校验文件归档到 `dist/history/0.9.3-f3348e7/`，新旧成品均与各自校验文件一致。
- 保留手动选择安装目录。未安装或启动程序，未读取实机设备，未重跑单测、CI 或推送。用户自行安装后验证。

<a id="source-reduction-20261219"></a>
## 2026-12-19 15:01 · 保留功能的源码删减与验证

用户要求在保留功能的前提下删减一半代码，并取消默认暂停测试和构建。已更新 [AGENTS.md](../AGENTS.md) 和当前交接说明。版本仍为 0.9.3。本轮仅本地提交，未制包、安装、启动应用、读取实机设备或推送。

### 计数和结论

分别从 `c81f15d` 和 `5876c3f` 的 Git 快照统计已跟踪的 `.rs`、`.c`、`.h`、`.ps1`、`.nsi`、`.nsh` 物理行。计入测试、工具、内含的上游源文件、注释和空行。文档、静态资源、数据、清单和构建产物不计。净值已扣除新增实现和测试。

| 范围 | 删减前 | 删减后 | 净减 |
| --- | ---: | ---: | ---: |
| 独立电量读取器 | 72,638 | 55,158 | 17,480 |
| 宿主 | 64,904 | 64,240 | 664 |
| 界面 | 53,805 | 53,239 | 566 |
| 其余代码 | 24,441 | 24,441 | 0 |
| 合计 | 215,788 | 197,078 | 18,710 |

总量下降 **8.67%**。其中 Rust 从 195,793 行降至 177,083 行，下降 9.56%。要减半还需净删 89,184 行。对 Rust 按 Git 文件顺序逐行去首尾空白，跳过空行和以 `//` 开头的行，在每个文件内取连续 10 行、合计至少 90 字节的片段。重复出现的片段按覆盖行去重计数，从 5,249 行降至 1,812 行。这个筛查只衡量完全相同的片段，不能据此认定剩余代码均不可精简或重复处均可直接删除。

保留各型号专有的报文校验、设备断开与超时处理、读取器不可用时的宿主回退、既有用量游标和备份兼容路径。继续做大范围架构替换需要分别核对硬件、窗口和历史数据的行为，目前没有证据足以确认再删近九万行仍能保留功能。

### 改动

- 电量读取器按协议分组声明匹配表。合并设备注册与快照构造，删除未接入的配置、详情、空诊断等代码。共享部分接收器的检查、锁和读取流程，保留型号差异及独立状态。来源见[读取器说明](../apps/battery-reader/README.md)。
- 宿主合并用量累加与增量状态处理、录屏项目历史更新、搜索预览元数据和备份 ZIP 校验。
- 界面复用文本替换、命中定位、工具窗口启动、下拉框、设置搜索项、用量汇总和剪辑参数处理。另以 `9550a96`、`9072991` 单独更新剪贴板导航、置顶、容量及删除后选择状态的旧测试。

### 离线验证

- `cargo check --locked --offline --workspace --all-targets --all-features --message-format short` 通过。`git diff --check c81f15d 5876c3f` 通过。
- `cargo test --offline --locked -p highlighter-native --bin highlighter-native` 通过 52 项。旧导航测试原先无法编译，调整后另有 3 项旧断言在改动前后的产品代码上都失败。按现有行为修订测试后，基线产品代码与当前产品代码均通过同一组 52 项测试。
- `cargo test --offline --locked -p highlighter-host --lib -- usage:: local_search:: recording:: settings::data::backup:: settings::search::` 通过 46 项，另 38 项未选中。`cargo test --offline --locked -p highlighter-battery` 通过 4 项。共 102 项，未跑全仓测试或 CI。
- 临时离线对照独立于上述计数。逐项比对 686 条设备记录的 8 个字段及顺序，核对 99 个后端名与编号、98 个附加后端的遍历顺序和 80 个 ROG 产品编号。9 个后端在假定型号匹配的前提下，设备实例路径解析对 4,212 组合成输入返回相同结果。Codex 和 DSH 合成记录首次保存的游标状态 JSON 与原版相同，追加记录的增量用例通过。
- 实机待确认项包括外设插拔、电量读取与回退、输入法和剪贴板交互、工具窗关闭及录屏编辑。现有 14:18 的安装包未变更，不能用它验证本轮源码。

<a id="capture-shutter-preroll-setup"></a>
## 2026-12-19 14:18 · 截图快门音预热版已制包

- [0.9.3 安装包](../dist/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · **2026-12-19 14:18:41** · Windows x64，未签名，**34,881,229 字节**，SHA-256 `66645a77df71c9ca8fecac04f0a867cd94b7ce50bddd38415b7fa415e80a2265`。
- 基于 `f3348e7`，包含 `ef8fd57` 的[截图快门音预热](#capture-shutter-preroll)。锁定依赖离线 Release 构建五个程序，重新编译宿主和主程序，复用未变更的划词工具栏、电量读取器和独立 OCR。用量模块有 29 条既有警告。新版宿主 SHA-256 为 `9a2444f7ec32295065e2dd0b6500fb5e079821258aceaccaaca85be767cc8ae6`。
- `tools/setup/build.ps1 -VerifyPayload` 解包核对全部 16 项载荷哈希，第三方声明覆盖 294 个 crate、214 份去重文本。ProductVersion 0.9.3 / FileVersion 0.9.3.0，成品摘要与校验文件一致。13:24 旧包及校验文件已归档并核对摘要。
- 用户自行安装。未执行测试、CI、安装、启动或推送。无背景音乐时的连续快门声、截图响应和空闲资源占用仍待实机确认。

<a id="capture-shutter-preroll"></a>
## 2026-12-19 14:14 · 截图时按需预热快门音输出

- **用户实机反馈。** USB 或 2.4 GHz 接收器输出时，第一声响，后续变轻。调 Windows 音量会先听到系统提示声，下一次截图又响。关闭音频增强无改善。后台低音量播放音乐时，连续五次截图均与调音量后的第一声一样响。持续播放会改变复现结果，暂不能确定是哪一层削弱了短音频。
- **源码。** `ef8fd57` 在[交互截图入口](../apps/host/src/surface.rs)安排一次 Windows 线程池回调，与画面采集并行。[快门音模块](../apps/host/src/surface/shutter.rs)在后台读开关、按需打开 WASAPI 共享输出并预填 60 毫秒静音。窗口准备较慢时，后续只补足到 35 毫秒。画布可见后截图线程发一次非阻塞通知，后台在同一条流上提交原有 130 毫秒双段快门声。保留原音频和系统音量。打开共享输出或提交快门音失败时回退到原来的 `PlaySoundW`，成功提交后不再补响。
- **资源与时序。** 截图线程不等设备、缓冲或播放完成。最多一条快门任务，忙时跳过重叠请求。静默截图、复用已有画布不提交任务，开关关闭不打开设备，失败或取消不发播放通知。等待可见信号最多 750 毫秒，超过显示时间 200 毫秒的通知丢弃，排空等待上限为 300 毫秒。结束后停止并释放音频流，无专用常驻线程、循环静音或后台采样。上述时限只约束自身等待，无法中断驱动内部调用。
- **交付与待确认。** 仅核对源码、绑定和差异，未编译、测试、启动、安装或制包。13:24 的 0.9.3 包不含本次修订。声音可能比画面晚几十毫秒，设备若忽略全零静音仍可能削弱起音。无背景音乐时的连续响度、截图响应和空闲资源占用均未实机确认。

<a id="search-order-shutter-setup"></a>
## 2026-12-19 13:24 · 划词下拉框、搜索分类排序和增强快门音版已制包

- [0.9.3 归档安装包](../dist/history/0.9.3-7bbdde5/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/history/0.9.3-7bbdde5/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · **2026-12-19 13:24:29** · Windows x64，未签名，**34,869,747 字节**，SHA-256 `5461837191658cc1de330650576d8563ce36c9a2e25989653deaa7d208a9a22a`。
- 按用户要求基于 `7bbdde5` 构建，包含[划词内置下拉框对齐与本地搜索分类排序](#selection-width-search-order)及[快门音调整](#capture-shutter-level)。五个程序均已完成锁定依赖的离线 Release 构建，更新主程序和宿主，复用未变更的划词工具栏、电量读取器和 OCR 程序。用量模块仍有 29 条既有编译警告。已核对宿主内嵌的 11,510 字节音频与新版素材一致。
- `tools/setup/build.ps1 -VerifyPayload` 解包核对 16 项文件哈希，第三方声明覆盖 294 个 crate、214 份去重文本。成品 SHA-256 与校验文件一致，ProductVersion 0.9.3 / FileVersion 0.9.3.0。12:59 旧包和校验文件已归档至 `dist/history/0.9.3-9c4017b/` 并核对摘要。
- 未运行测试或 CI，未安装、启动应用或推送。待用户安装后确认下拉框宽度、分类拖动与箭头排序、保存后的搜索分类顺序及快门音听感。

<a id="capture-shutter-level"></a>
## 2026-12-19 13:11 · 提高截图快门音的平均电平

- 用户反馈「截图与保存」中的快门音几乎听不到。宿主通过 `include_bytes!` 嵌入 [shutter.wav](../apps/host/assets/shutter.wav)，打开交互截图窗口时由 `PlaySoundW` 按快门音开关异步播放一次。原音频峰值已达 −1.94 dBFS，但两段声音都衰减得很快。
- `8499148` 分段提升原声的衰减部分，使用 4 倍过采样软限幅，保留两次起音的位置、130 毫秒时长、44.1 kHz 单声道 16 位 PCM 格式和 11,510 字节大小。整段 RMS 从 −24.36 提至 −15.74 dBFS，估算真峰值 −1.0 dBTP。无需运行时处理，未改系统音量和播放逻辑。
- 以上为音频素材数据。未编译、测试、安装、启动应用或实机试听。12:59 的 0.9.3 Setup 未包含该改动，待重新构建宿主后由用户确认实际听感。

<a id="selection-width-search-order"></a>
## 2026-12-19 13:09 · 划词思考强度下拉框对齐与本地搜索分类排序

- 用户实机截图显示，划词翻译、解释的思考强度下拉框比语言选择框宽，本地搜索的分类编辑列表缺少排序操作。
- `3a4a06e` 将两处内置思考强度选择框与语言、搜索引擎、追问轮数统一为同一宽度，简繁中文 114、英文 168 逻辑像素。保留自定义功能的宽度和原有模型调用逻辑。
- `47a9da5` 让搜索分类与划词工具共用排序提示和上下箭头。拖动左侧手柄到目标行，或用箭头逐行移动。分类标识、名称与规则一起移动，保留未保存的编辑。点击「保存分类」后，下次打开本地搜索按新顺序展示。已更新使用说明和设置搜索词。
- 本轮仅核对源码差异，未编译、测试、启动应用或制包。12:59 的 0.9.3 Setup 不含本轮改动，待后续交付及用户实机确认。

<a id="selection-reasoning-setup"></a>
## 2026-12-19 12:59 · 供应商与划词思考档位联动版已制包

- [0.9.3 安装包](../dist/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · **2026-12-19 12:59:12** · Windows x64，未签名，**34,853,410 字节**，SHA-256 `77c35f6d246de9f7e42a4a80eb41cd755d271129dedd57b4b55a107f18621e8b`。
- 按用户要求构建，包含[思考档位配置及优先级变更](#selection-reasoning-levels)。首次编译发现导入目录调用模型标签时缺少供应商地址。`9c4017b` 补传编辑器中的地址，五个程序的锁定依赖离线 Release 构建随后成功。更新主程序、宿主、划词工具栏，沿用未变更的电量读取器和 OCR 程序。用量模块仍有 29 条警告。
- `tools/setup/build.ps1 -VerifyPayload` 解包核对 16 项文件哈希。第三方声明覆盖 294 个 crate、214 份去重文本。成品 SHA-256 与校验文件一致，ProductVersion 0.9.3 / FileVersion 0.9.3.0。12:16 版及校验文件已归档至 `dist/history/0.9.3-d39c9af/`，已复核原摘要。
- 未运行测试或 CI，未安装、启动应用、调用模型或推送。待用户安装后确认模型档位多选、划词选项联动和真实接口表现。

<a id="selection-reasoning-levels"></a>
## 2026-12-19 12:37 · 供应商声明思考档位，划词工具决定请求强度

- 按用户要求，`246276a` 将供应商模型详情改为「支持思考模型」和「支持的思考档位」多选。勾选「关」表示允许关闭思考。仅支持开关的模型显示对应选项，固定思考模型不提供虚构的档位。旧记录保留支持声明，缺少档位清单时使用接口预设，旧的启用开关与单一档位不再覆盖划词选择。
- 划词翻译、解释和自定义功能按已保存的功能模型显示可选项。自定义功能未单独绑定时沿用解释模型，强度独立。内置功能选择后立即保存，自定义功能随划词工具编辑器保存。重新进入划词工具刷新选项，保留编辑草稿。
- 保留旧版关、低、高、最高的存储编号。首轮和追问使用同一规则。模型不支持时置灰且请求省略思考参数。原选择失效时优先关、自动或最低可用强度，仅支持开关时原非关闭档位对应开。回退不改写原偏好。截图 OCR、图片理解和连接测试不借用划词强度。
- 已核对源码调用路径和变更差异，未编译、测试、请求真实接口、启动应用、制包或推送。12:16 的安装包尚未包含该改动。

<a id="remove-model-defaults-setup"></a>
## 2026-12-19 12:16 · 移除默认参数页签的 0.9.3 x64 Setup 已制包

- [0.9.3 安装包](../dist/history/0.9.3-d39c9af/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/history/0.9.3-d39c9af/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · **2026-12-19 12:16:31** · 未签名，**34,834,547 字节**，SHA-256 `5ae26ea31def5e996c806ac7130c095e0a4b310a3d59c8545a0789a6c3904e78`。
- 按用户要求基于 `2c1875b`（程序源码 `d39c9af`）构建，包含[默认参数移除](#remove-model-defaults)及[供应商品牌图标](#provider-logos-setup)。五个程序锁定依赖离线 Release 构建成功。更新主程序、宿主与划词工具栏，沿用未变更的电量读取器和 OCR 程序。主程序用量模块仍有 29 条警告。
- `tools/setup/build.ps1 -VerifyPayload` 解包核对 16 项文件哈希。第三方声明覆盖 294 个 crate、214 份去重文本。成品摘要与校验文件一致，ProductVersion 0.9.3 / FileVersion 0.9.3.0。12:07 版及校验文件已归档至 `dist/history/0.9.3-decb205/`，已复核原摘要。
- 未运行测试或 CI，未安装、启动应用或推送，待用户自行安装实测。

<a id="remove-model-defaults"></a>
## 2026-12-19 12:13 · 移除模型与翻译的默认参数页签

- 用户要求直接取消该页及其中三项配置。`d39c9af` 移除页签、搜索入口、失焦保存、旧配置读写及相关文案，更新使用指南。「模型与翻译」保留供应商与功能模型，原有翻译和 AI 开关不变。
- 图片识别优先使用模型最大输出，未设置时保留 4096 Token 的自动上限，并按上下文缩减。温度沿用现有请求逻辑。截图 OCR 翻译和重试固定以中文为目标。划词翻译语言仍由划词工具控制。
- 新备份不再包含旧参数，旧备份仍接受原有大小范围内的字段，恢复时跳过。未改动用户本机数据。已核对源码引用和变更差异，未编译、运行测试、启动应用、制包或推送。上一个 12:07 版 Setup 不含此变更。

<a id="provider-logos-setup"></a>
## 2026-12-19 12:07 · 模型供应商品牌图标修订版已制包

- [0.9.3 安装包](../dist/history/0.9.3-decb205/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/history/0.9.3-decb205/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · Windows x64，未签名，**34,867,997 字节**，SHA-256 `6b998786b016d2e6534ff05e216a0275991e55d24b6a0ee9877d40453a81d8cb`。
- 用户反馈上一版没有交互稿的供应商图标。原生页共用首字占位控件，未接入预览的 SVG。程序源码 `decb205` 复用预览中的 9 种图形，用 Lobe Icons 补齐其余品牌，百度千帆使用百度智能云图标。21 个预设及自定义入口均使用内置资源。见[图标来源和映射](../apps/ui/assets/providers/README.md)。
- 列表、搜索结果、详情标题、窄窗选择器旁和添加窗口均已接入。图标跟随预设，旧配置可按服务地址匹配，不改变模型请求和密钥处理。
- 五个程序的锁定依赖离线 Release 构建成功，主程序仍有用量模块的 29 条警告。`tools/setup/build.ps1 -VerifyPayload` 已核对 16 项文件哈希，成品摘要与校验文件一致。第三方声明包含 294 个 crate、214 份去重文本，已核对包内 Lobe Icons 许可。11:44 版及校验文件已归档并复核摘要。
- 未运行测试或 CI，未安装、启动或推送。各缩放比例下的图标显示和旧配置匹配待用户实机确认。

<a id="provider-editor-setup"></a>
## 2026-12-19 11:44 · 模型供应商与单模型能力设置已制包

- [0.9.3 安装包](../dist/history/0.9.3-ca0b1b9/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/history/0.9.3-ca0b1b9/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · Windows x64，未签名，**34,858,117 字节**，SHA-256 `3be8072d11e7252380e7cee18cbf5c2da3601585e9b7c3ddaa9f7d673821a617`。
- 用户反馈此前试测功能基本符合要求，确认[供应商交互预览](model-providers/preview.html)并要求开发和制包。本次改动集中在「设置 → 模型与翻译 → 供应商」。翻译和解释仍在「功能模型」选择各自使用的模型。
- `ca0b1b9` 接入原生分栏、窄窗选择器、搜索、修改提示、21 个预设和自定义兼容接口。可选择推荐模型、获取并勾选目录或手动添加。展开模型后可修改 ID、显示名称、上下文长度、最大输出、图片输入、思考能力及开关和档位。改 ID 时保留原功能分配。点击「测试」会向该供应商发送简短请求，可能产生费用。
- `aa817a7` 接入按模型保存和请求参数。旧模型未配置思考时沿用原逻辑。上下文按文本本地估算，图片和推理消耗以服务返回为准。高级连接支持请求路径、目录路径、超时及划词流式选项。`090cfee` 将请求路径纳入旧对话续问判断，接口变化后限制续问。密钥留空保留既有值，清除需保存，修改服务地址需重新输入。
- 五个程序的锁定依赖离线 Release 构建成功，主程序用量模块仍有 29 条警告。`tools/setup/build.ps1 -VerifyPayload` 用 7-Zip 解包比对 16 项文件哈希。第三方声明覆盖 294 个 crate 和 213 份去重文本。成品 SHA-256 与校验文件一致，ProductVersion 0.9.3 / FileVersion 0.9.3.0。11:01 版及校验文件已归档并复核摘要。
- 未运行测试或 CI，未安装、启动程序、调用模型服务或推送。待用户安装后确认原生布局、旧配置读取与保存、实际服务目录及翻译、解释和图片输入表现。预设能力和档位可手动调整，尚未逐一在服务端确认。

<a id="prefilled-input-setup"></a>
## 2026-12-19 11:01 · 预填输入框选区修订版已制包

- [0.9.3 安装包](../dist/history/0.9.3-cfe0497/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/history/0.9.3-cfe0497/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · **2026-12-19 11:01** · 未签名，**34,810,190 字节**，SHA-256 `1e7ca73839451330609c834f40b1fa933b4cad60c002049459bfe32b3963a0d3`。
- 按用户要求基于 `041905b`（程序源码 `cfe0497`）制包，包含下方[输入框修订](#prefilled-input-selection)。五个程序的锁定依赖离线 Release 构建成功。主程序重新编译，用量模块仍有 29 条未使用代码警告。其余四个程序由 Cargo 判定为最新，沿用已有产物。
- `tools/setup/build.ps1 -VerifyPayload` 用 7-Zip 解包核对 16 项载荷哈希。第三方声明覆盖 294 个 crate、213 份去重文本。成品 SHA-256 与校验文件一致，ProductVersion 0.9.3 / FileVersion 0.9.3.0。10:42 版和校验文件已移存 `dist/history/0.9.3-a603fc7/` 并复核摘要。
- 未运行测试或 CI，未安装、启动应用或推送。预填字段和焦点切换效果待用户自行安装确认。

<a id="prefilled-input-selection"></a>
## 2026-12-19 · 预填输入框同时显示整段选区

- 用户实机截图显示，[供应商编辑页](../apps/ui/src/home/models/editor.rs)的显示名称、API 地址、模型 ID 和名称同时有浅青色高亮。多个页面共用的[单行输入框](../apps/ui/src/input.rs)创建时将选区设为 `0..content.len()`，绘制选区时没有检查焦点。使用 Tab 聚焦后直接输入可能替换整段预填值。用户未反馈已有数据丢失。
- `cfe0497` 将单行框初始选区收拢到末尾，失焦时从开头显示长地址和路径。单行与[多行](../apps/ui/src/input/lines.rs)只在控件有焦点时显示选区，保留原有鼠标选择、Ctrl+A、输入法组合回滚和文档定位。录制工作台重命名、示例工作区首次打开字号编辑时显式选中原值。
- 已用 rustfmt 只读解析四个 Rust 文件并核对 Git 差异。未编译、测试、启动、安装、制包或推送，10:42 的 0.9.3 包仍是旧行为。待实机确认首次展开时无多处高亮，Tab 进入可追加文字，鼠标选择与手动全选只高亮当前框。

<a id="corners-search-clipboard-setup"></a>
## 2026-12-19 10:42 · 主窗底角、搜索筛选与剪贴板图片修订版已制包

- [0.9.3 归档安装包](../dist/history/0.9.3-a603fc7/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/history/0.9.3-a603fc7/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · **2026-12-19 10:42** · 未签名，**34,816,565 字节**，SHA-256 `5ef56e242c1bdfe4f3ca50cdbb80e60e0edbdca10a4a992d0859953cd3de067b`。
- 按用户要求基于 `c56d034`（程序源码 `a603fc7`）制包，包含下方[三项安装反馈修订](#installed-corners-search-clipboard)。五个程序的锁定依赖离线 Release 构建成功。重新编译宿主、主程序和划词工具栏，电量与独立 OCR 沿用已有的最新产物。用量模块仍有 29 条未使用代码警告。
- `tools/setup/build.ps1 -VerifyPayload` 通过 7-Zip 解包核对 16 项载荷哈希。第三方声明覆盖 294 个 crate、213 份去重文本。成品 SHA-256 与校验文件一致，ProductVersion 0.9.3 / FileVersion 0.9.3.0。10:20 安装包及同名校验文件移存 `dist/history/0.9.3-1ce4886/`，归档后已复核摘要。
- 未运行测试或 CI，未安装、启动应用或推送。实际交互和图片记录仍待用户自行安装确认。

<a id="installed-corners-search-clipboard"></a>
## 2026-12-19 · 主窗底角、搜索切换与剪贴板图片收录

用户安装后报告三项问题，并提供了主窗底部两个白角的截图。源码修订基于 `c306cba`，沿用 0.9.3。用户当次的图片来源、剪贴板格式和具体跳过原因未知。

| 用户实机反馈 | 源码定位与改动 | 实机待确认 |
|---|---|---|
| 主窗底部左右溢出 | 工作区有圆角，底栏的矩形底色铺到了圆角外。`b3319fb` 让[状态栏](../apps/ui/src/home/chrome.rs)按外圆角减去边框厚度绘制，搜索底栏直接沿用父层底色 | 关注主窗两个下角、不同缩放和自定义圆角，原有文字位置与配色应保持一致 |
| 本地搜索切筛选闪动、出现表格状横线 | [查询和结果行](../apps/ui/src/local_search.rs)此前先清空列表，数据返回后为前八行绘制 100 毫秒边框。`6ec98ae` 移除逐行闪框和闲置行边框，保留上次列表、关键词高亮和计数，整批替换结果。等待时禁止操作旧行，超出 150 毫秒提示正在搜索，清空输入和查询失败均移除旧结果 | 连续切换分类、匹配路径和排序，确认无闪白、无整排横线，旧项不能被回车打开或点击复制。横线的现场来源尚未独立复现 |
| 复制图片后历史里看不到 | `254d5ac` 让[截图复制](../apps/host/src/surface/dib.rs)优先使用同线程宿主作为剪贴板所有者，避免编辑窗销毁时所有者变化。`5141a62` 在[格式选择](../apps/ui/src/clipboard/native.rs)和[图片读取](../apps/ui/src/clipboard/formats.rs)中支持常见 24/32 位扩展 DIB、DIBV5、32 位掩码位图及 PNG、JPEG、WebP、BMP 内存数据。压缩图先释放剪贴板再解码。`a603fc7` 让[空分类](../apps/ui/src/clipboard/updates.rs)直接显示首条匹配记录 | 开启历史与静态图片记录后，关注普通截图、透明截图及浏览器复制图片的收录、缩略图、重开后回读和再复制。已有内容时保留原刷新提示，避免打断浏览 |

图片仍限制单张 900 万像素，显式透明度按截图编辑器的白底合成规则转换为历史库的非透明 BGRA。文件列表仍仅保存路径。保留暂停、私密标记、排除来源、所有者和序号校验，图片失败不会改收附带的网址。

已用 rustfmt 只读解析本轮 10 个 Rust 文件并检查 Git 差异。未读取用户剪贴板，未编译、运行测试或 CI、启动应用、安装、制包或推送。10:20 安装包保持原样。

<a id="installed-ui-feedback-setup"></a>
## 2026-12-19 10:20 · 主窗、用量统计与本地搜索反馈修订版已制包

- [0.9.3 归档安装包](../dist/history/0.9.3-1ce4886/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/history/0.9.3-1ce4886/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · **2026-12-19 10:20** · 未签名，**34,800,656 字节**，SHA-256 `ff094f258fd77349be6d8adcadc1c16d0865feb18fae68d665d67e0be26f47ff`。
- 按用户要求基于 `b8ece84`（程序源码 `1ce4886`）制包，包含下方[安装反馈修订](#installed-ui-feedback)。五个程序的锁定依赖离线 Release 构建成功。重新编译宿主和主程序，电量、划词工具栏和独立 OCR 沿用 Cargo 判定为最新的产物。主界面编译有 29 条未使用代码警告。
- `tools/setup/build.ps1 -VerifyPayload` 通过 7-Zip 解包核对 16 项载荷哈希。第三方声明覆盖 294 个 crate、213 份去重文本。成品 SHA-256 与校验文件一致，ProductVersion 0.9.3 / FileVersion 0.9.3.0。09:40 安装包与同名校验文件已存入 `dist/history/0.9.3-8cd5ac9/`。
- 未运行测试或 CI，未安装、启动应用或推送。实际交互和 Everything 连接状态待用户安装确认。

<a id="installed-ui-feedback"></a>
## 2026-12-19 · 新版安装后的主窗、用量与本地搜索反馈

用户反馈来自安装新版后的操作，未提供安装包哈希。以下为基于 `bde212c` 的源码修订，版本号仍为 0.9.3。当前安装与 09:40 的 Setup 均未更动。

| 用户实机反馈 | 源码定位与改动 | 待实机确认 |
|---|---|---|
| 关闭、最小化按钮过大，调整主窗后关闭再从托盘打开会恢复默认尺寸 | 原按钮 48×52，窗口新建时固定取 1024×730。[Argus](https://github.com/Ray-lea/Argus/blob/main/docs/design/window.md#标题栏与窗口按钮) 使用 46×32 的右上角按钮并留出拖动区。[Arke](https://github.com/Koimsurai/Arke/blob/9b32d3f2f003e0d6b50d49cf118b2f1f237bfdfc/crates/app/src/explorer/view/buttons.rs#L136-L221) 使用与其他控件等高的圆角方按钮。Highlighter 保留原点击逻辑，改为 32×32、图标 12。手动缩放结束后按当前 DPI 保存普通窗口客户区逻辑宽高到 Native 的 `HomeWindowSize`，不保存坐标。见 `8b247d6`、`284cf06` | 关闭后从托盘打开，恢复上次普通窗口尺寸。换屏受可用工作区限制，最小化、最大化不覆盖记录 |
| 热力图悬停没有数值，52 周过密 | 小时格原本只有辅助标签，年度格无悬停事件，周列可收缩。参考原版 `config/routes/usage.js` 的独立滚动区和最新周定位。[新实现](../apps/ui/src/home/usage/heatmap.rs)保留原色阶，年度格 14 像素、间隔 3 像素，固定星期列，支持拖动、点轨道、滚轮和方向键。见 `8975502` | 切入 52 周时最右侧为本周，横滚后悬停不回跳。历史空白日显示零，未来格无数值。提示可见日期、完整 Token 数、对话数，计费数不同时另列。小时视图显示当前筛选范围内的星期与小时汇总 |
| 跨日期切换生硬，会话卡过长，工具调用中间空白 | `34beaa4` 将趋势高亮和提示位置改为 115 毫秒缓动，区间、指标和详情数据切换用 180 毫秒淡入，遵循减少动态设置。`2bd833c` 让最耗会话默认显示 5 条，双栏且技能不足 3 条时显示 3 条，双栏展开后列表限高。工具调用在内容宽度达到 760 像素且至少两项时按行排两列，比例条使用中间空间 | 快速扫过日期时数值跟随目标日期，切换详情时不混用前一天数据。会话仍能搜索、排序、展开，窄屏可读 |
| 搜索窗拖不动、弹在主窗背后，横向筛选不便 | 搜索框占满原拖动区。Windows GPUI 应用级激活为空操作，复用时仅按进程选窗可能命中隐藏窗口。`02a215f` 仅唤起带标记的面板，在面板线程显示并请求前台。`fb8432c` 使用主窗背景、侧栏选中条、圆角工作区和竖排分类 | 首次和一分钟内再次打开均在主窗前、光标可输入，拖标题或搜索框右侧可移动。切走隐藏，不长期置顶。自定义分类、清空、路径匹配、排序和空格预览仍可用 |
| 输入时卡住，底栏连接提示与设置页已就绪不一致 | 失焦取消查询后等待标记可能残留。两窗分进程检查，旧底栏不会采纳实际查询成功，设置页也可能显示旧结果。`2770673` 合并待查词、恢复中断查询、后台合并结果，真实有效回包更新状态，缓存不作为连接证据。设置页可见且重新激活时刷新。`e812f29` 使用不可变快照绘制可见行，限制同时读取 3 个图标。`1ce4886` 支持重新检查、保留部分命中。搜索窗不再根据一次 `*.exe` 零命中断定整个索引为空 | 输入途中切走再打开，等待能结束。快速改词只接受最后一批，分页后仍能键盘选择。连接正常时两处状态一致，连接中断时保留失败提示，恢复后可重查。用户当次卡死尚无实机复现证据 |

本轮仅核对源码、用 rustfmt 解析改动的 Rust 文件并检查 Git 差异。未编译、运行测试或 CI，未启动程序、读取用户搜索内容、安装、制包或推送。旧版交付记录继续保留。

<a id="visual-v2-setup"></a>
## 2026-12-19 09:40 · 第二版主窗设计与动效已并入 0.9.3 x64 Setup

- [0.9.3 归档安装包](../dist/history/0.9.3-8cd5ac9/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/history/0.9.3-8cd5ac9/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · **2026-12-19 09:40** · 未签名，**34,764,603 字节**，SHA-256 `ee646233df71ee7770f153c4eb291e8f519681ddff48c68f44dae5e98c8c95f5`。
- 按用户要求基于 `c7749e0` 制包。首次 Release 编译时主色色板选中和透明边框类型不一致，已在 `8cd5ac9` 统一为 Rgba。主工作区四项与独立 OCR 工作区一项均以锁定依赖离线构建成功，主界面有 29 条未使用代码警告。新版 `highlighter-native.exe` 为 38,052,352 字节。
- `tools/setup/build.ps1 -VerifyPayload` 通过 7-Zip 解包核对 16 项载荷哈希。第三方声明覆盖 294 个 crate、213 份去重文本。成品哈希与校验文件一致，ProductVersion 0.9.3 / FileVersion 0.9.3.0。00:05 版与同名校验文件已移存 `dist/history/0.9.3-e40e16d/`。
- 未运行测试或 CI，未安装、启动应用或推送。待用户体验切页、悬停、主题和用量折叠。网页预览黑框的处理仅涉及预览文件，原生版效果待确认。

## 第二版主窗设计与动效 · 制包前记录

按用户对第一版风格与交互的反馈，研究 Argus 和 Arke 的公开截图、设计规范及动效定义。基于 `d9d4a86` 完成原生主窗与导航、取景图标、外观缩略图和色板、用量概览、实测高度折叠、切页时下拉定位调整。提供[预期图、交互稿与待验收清单](navigation-redesign/v2/README.md)。未编译、测试、运行或制包，上一版 Setup 保持原样。

<a id="dropdown-audit-setup"></a>
## 2026-12-19 00:05 · 全应用下拉框统一并入 0.9.3 x64 Setup

按用户「构建setup安装包」要求制包，版本仍为 0.9.3。未运行测试/CI、未安装或启动应用、未推送。

- [0.9.3 归档安装包](../dist/history/0.9.3-e40e16d/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/history/0.9.3-e40e16d/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · `2026-12-19 00:05` · **34,731,510 字节** · 未签名；SHA-256 `67935fd9c34f6a2d75552fbf3e80694ccced235b0cfa599c69c5b44564e3e450`，与校验文件一致；ProductVersion 0.9.3 / FileVersion 0.9.3.0。
- 源码 `9be2401`（程序源码 `e40e16d`，含上节全应用下拉框统一改动）。按锁文件离线 Release 重新编译 `highlighter-native`（2026-12-19 00:04:44，37,908,992 字节，既有 29 条未使用警告、改动文件无新警告）；Cargo 判定 `highlighter-host`、`highlighter-battery`、`selection-toolbar` 与独立工作区 `highlighter-ocr` 为最新，沿用既有 Release 产物；两条 `cargo build --locked --offline --release` 均退出 0。运行 `pwsh -NoProfile -File tools/setup/build.ps1 -VerifyPayload` 成功：7-Zip 解包核对 **16 项载荷哈希** 通过，第三方声明 **294 个 crate、213 份去重文本**，成品摘要与校验文件一致。
- 制包前已核对 23:35 旧包（34,640,332 字节，SHA-256 `2145be4cb609500d39a0557e57f6f6f39160f7ac2d13ace40643ed2ece0a2442`）与同名校验文件，并原样移存 `dist/history/0.9.3-0375a9d/`（含同名 `.sha256`）。
- **待确认**　新包未安装、未实机验证；需用户自行安装后确认上节列出的录制剪辑编辑页、模型设置、划词/自定义功能/OCR、截图历史版本、文档识别与智能拆图的下拉框均已与「全部来源」同款并正常交互；既有搜索窗口排序、录制工作台及其他功能实机项仍待逐项确认。

<a id="dropdown-audit"></a>
## 2026-12-18 · 全应用下拉框统一（源码；后已随 00:05 Setup 入包）

**用户实机反馈**　附图为录屏页面的录制历史编辑页（“录制剪辑”）：导出设置的「MP4 / 原始尺寸 / 标准画质」等触发器样式不一致，点击后仍弹出白色原生系统菜单。用户要求修复该页，并检查其他页面还有哪些下拉框风格未统一，一并修改。版本仍为 0.9.3。

- `e40e16d`　[共用选择器](../apps/ui/src/home/filter_popup.rs)：`Picker::button`/`sort_button` 的 id 改为 `impl Into<SharedString>`，`Menu.id`、`last` 与 `triggers` 同步为 `SharedString`，支持动态行控件（如 `feature-provider-{i}`、`block-kind-{id}`、`zoom-scale-{i}`）；`button` 提为 `pub(crate)`，新增 `is_open`；浮层优先级由 1 提为 3，使选择器面板能显示在对话框、预览查看器（优先级 2）之上。现有 `setting` 与 `button` 调用方式不变。
- 同提交　[录制剪辑编辑页](../apps/ui/src/home/recording/editor.rs)、[局部放大](../apps/ui/src/home/recording/zoom.rs)：导出格式/导出分辨率/导出质量/导出帧率（GIF 时为格式/GIF 长边/GIF 帧率）、音频/系统音轨/麦克风音轨音量、背景画布边距与圆角、每段局部放大的倍率与时长全部由 `option_control`/`control` + 原生 `toolbar::choose` 改为 `self.picker.button`（复用录屏页已有的 Picker）。导出与画布参数继续走原 `Setting::set`、`adjust_frame`，音量继续走 `apply_mix`；局部放大触发器显示当前倍率/时长而非静态“倍率/时长”文字，选项值仍按原范围校验后写回并定位到该段中点。`recording::Page::handle_key` 在 Picker 打开时让位，避免空格/方向键/ Esc 先触发播放器快捷键。
- 同提交　[模型设置](../apps/ui/src/home/models.rs)（[默认参数](../apps/ui/src/home/models/defaults.rs)、[功能模型](../apps/ui/src/home/models/features.rs)、[供应商编辑](../apps/ui/src/home/models/editor.rs)、[Coding Plan 向导](../apps/ui/src/home/models/wizard/guide.rs)/[弹窗](../apps/ui/src/home/models/dialog.rs)）：`Models` 新增自己的 Picker；默认翻译目标语言、功能模型的供应商/模型、供应商启用状态/API 协议/连接测试模型、Coding Plan 各行模型选择全部改为 `picker.button`，稳定键为语言序号/供应商 ID/模型 ID/协议序号/模型序号等；功能模型供应商切换仍自动选首个适用模型并清空提示，无适用模型时按钮禁用并显示原提示。弹窗在 Picker 打开时不抢先处理 Esc/键盘。删除 `select`、`features::picker` 与 `choose_feature`。
- 同提交　[划词工具设置](../apps/ui/src/home/prompts.rs)、[自定义 AI 功能](../apps/ui/src/home/custom.rs)、[文字识别](../apps/ui/src/home/ocr.rs)：划词页 6 个选择器（翻译思考强度/原语言/目标语言、解释思考强度、搜索引擎、追问轮数）与自定义功能思考强度改用 Home 的 `self.picker.button`，文案改为渲染时 `tr` 并保留追问关闭时的禁用及引擎草稿保存语义；OCR 识别模型（单选项）改用 `picker.button`，`paddle_rows`/`engine_rows` 改为可变 Context。
- 同提交　[截图历史](../apps/ui/src/home/shots/view.rs)：预览查看器的版本下拉改用 Gallery 已有的 `self.filters.button`，选择版本仍调用 `change_version`；`Gallery::key` 在 Picker 打开时让位。历史卡片上的「版本 N」胶囊改为直接打开预览（随后可在查看器顶部版本下拉切换），移除原生 `Action::Versions`/`choose_version` 菜单，避免卡片虚拟列表内再嵌选择器。
- 同提交　[文档识别窗口](../apps/ui/src/document.rs)（[源图/选区切换](../apps/ui/src/document/sources.rs)、[块类型](../apps/ui/src/document/results.rs)）与[智能拆图窗口](../apps/ui/src/split.rs)（[单位](../apps/ui/src/split/view.rs)）：`Document`、split `Editor` 各新增 Picker；源图/选区、块类型（标题/正文/公式/插图/图注）与像素/百分比单位改用同款触发器与浮层；块类型直接按目标类型执行原转换（含丢弃旧图、同步编辑框文本、重测行高与选中滚动），单位换算与重新分块保持原逻辑。`Editor::key` 在 Picker 打开时让位。
- 同提交　清理：删除 [home/toolbar.rs](../apps/ui/src/home/toolbar.rs) 的 `choose`/`choose_setting`（最后一个原生弹出菜单调用点）、录制页的 `option_control`/`option_control_owned` 与模型页的 `select` 触发器。全应用下拉统一复用 `Picker`；保留的 `▾`/`⌄` 仅为展开/折叠控件（回答面板、模型详情），不属于下拉框；宿主托盘/右键/文件对话框仍按系统原生处理。
- **审计与检查范围**　已逐文件检索 `toolbar::choose`/`choose_setting`/`TrackPopupMenu`/`option_control`/`select(`/`⌄`/`▾`，改动 23 个 UI 源文件。`cargo check -p highlighter-native --bin highlighter-native --offline` 退出 0（29 条既有未使用警告，改动文件无新警告位置），`git diff --check` 通过。未运行单测、UI 自动化或其他测试，未启动应用、未实机截图、未制包或推送；23:35 的 0.9.3 Setup 与已有安装不含本改动。
- **待确认**　需用户安装重新构建的版本后确认：录制剪辑编辑页导出四类设置（GIF 三字段）、三条音轨音量、画布边距/圆角、每段放大倍率/时长下拉均与「全部来源」同款且选择生效；模型设置默认语言/功能模型/供应商启用与协议/测试模型/Coding Plan 各功能模型选择正常，弹窗内浮层可点选且 Esc 只关菜单；划词页 6 项选择与自定义功能思考强度、OCR 模型、截图历史查看器版本下拉、文档识别源图/块类型、智能拆图单位正常，深色/高对比主题及键盘/点外/Esc/滚动跟随无异常。

<a id="dropdown-consistency-setup"></a>
## 2026-12-18 23:35 · 下拉框统一样式并入 0.9.3 x64 Setup

按用户「构建setup安装包」要求制包，版本仍为 0.9.3。未运行测试/CI、未安装或启动应用、未推送。

- [0.9.3 安装包](../dist/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · `2026-12-18 23:35` · **34,640,332 字节** · 未签名；SHA-256 `2145be4cb609500d39a0557e57f6f6f39160f7ac2d13ace40643ed2ece0a2442`，与校验文件一致；ProductVersion 0.9.3 / FileVersion 0.9.3.0。
- 源码 `5c72c9d`（程序源码 `0375a9d`，含上节搜索排序与录屏工作台下拉框统一改动）。按锁文件离线 Release 重新编译 `highlighter-native`（23:35:09，36,948,480 字节，既有 29 条未使用警告、改动文件无新警告）；Cargo 判定 `highlighter-host`、`highlighter-battery`、`selection-toolbar` 与独立工作区 `highlighter-ocr` 为最新，沿用既有 Release 产物；两条 `cargo build --locked --offline --release` 均退出 0。运行 `pwsh -NoProfile -File tools/setup/build.ps1 -VerifyPayload` 成功：7-Zip 解包核对 **16 项载荷哈希** 通过，第三方声明 **294 个 crate、213 份去重文本**，成品摘要与校验文件一致。
- 制包前已核对 23:00 旧包（34,613,623 字节，SHA-256 `911a4860d8bec1cf2c05eef549280e29d22f92132954b9c44f2fcf1b98ad7acb`）与同名校验文件，并原样移存 `dist/history/0.9.3-ff5f01b/`（含同名 `.sha256`）。
- **待确认**　新包未安装、未实机验证；需用户自行安装后确认搜索窗口排序触发器与截图历史「全部来源」同款、点击弹出应用内锚定浮层（非系统菜单）、上下双箭头高亮正确、选择后重排且搜索框可继续输入、Esc/点外/方向键/Enter 可用；录屏工作台 6 个下拉框外观与浮层和「全部来源」一致、选择保存生效、录制中麦克风设备提示保留；深色与高对比主题及录制剪辑子页（本轮未改）仍待确认。

<a id="dropdown-consistency"></a>
## 2026-12-18 · 搜索排序与录屏工作台下拉框统一（源码；后已随 23:35 Setup 入包）

**用户反馈**　搜索窗口底部的排序下拉框没有和其他地方的下拉框保持一致；录屏工作台也有同样问题。按用户提示，以截图历史页面的「全部来源」下拉框为参考。版本仍为 0.9.3。

- `0375a9d`　[共用选择器](../apps/ui/src/home/filter_popup.rs)与[home 导出](../apps/ui/src/home.rs)：参考控件是 `filter_popup::Picker`（`button` + 锚定浮层）。本次将 `Picker` 及 `Key`/`Choice` 提为 `pub(crate)` 并从 `home` 导出，开放 `new`/`close`；保留原 `button` 默认单下箭头行为，把内部实现抽为 `button_with_indicator`，新增 `sort_button` 与 `Indicator::Sort`，新增 `is_open` 供窗口判断菜单是否打开。搜索窗口排序因此复用与「全部来源」相同的触发器尺寸/圆角/底色/展开悬停焦点态、浮层宽度/翻转/勾选/键盘与点外关闭；仅尾部指示改为两个 Segoe Fluent Icons 尖角箭头，当前方向用 `Tones.link`（即面板 `accent`），另一方向用 `Tones.secondary` 35% 淡化，深浅主题与高对比沿用现有色调。
- 同提交　[本地搜索窗口](../apps/ui/src/local_search.rs)：`Search` 持有 `Picker`；底部排序从裸文本与 `toolbar::choose` 原生菜单改为 `sort_button`，触发器只显示当前排序字段（默认「修改时间」）+ 上下双箭头高亮，点击展开原有八种排序的锚定浮层并勾选当前项。`set_sort_mode` 仍保存排序并重查、按路径恢复已加载范围选中项；菜单打开时窗口根键处理让位给 Picker，选择后焦点回到搜索框；`dismiss`/失焦与 `on_deactivate` 关闭菜单。上一轮的关闭叉移除、Esc 层叠关闭与输入框内清空保留。
- 同提交　[录屏工作台](../apps/ui/src/home/recording.rs)：`recording::Page` 持有 `Picker`；录制参数与声音区的六个下拉框（帧率、画质、倒计时、系统音量、麦克风设备、麦克风音量）由 `option_control` + 原生 `toolbar::choose` 改为 `self.picker.button`，复用「全部来源」同款触发器与浮层；选项用数字/设备 ID/质量键等稳定键提交并按原校验回写设置，保留录制中禁止改麦克风设备的提示与麦克风缺失项的当前显示。删除原 `choose_frame_rate`/`choose_quality`/`choose_countdown`/`choose_gain`/`choose_microphone` 五个原生 choose 方法，离开页面时关闭菜单。录制剪辑（编辑）子页不在「录屏工作台」标题范围，未改其控件。
- **检查范围**　`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（29 条既有未使用警告，`local_search.rs`、`recording.rs`、`filter_popup.rs` 无新警告），`git diff --check` 通过。未运行单测、UI 自动化或其他测试，未启动应用、未实机截图、未制包或推送；23:00 的 0.9.3 Setup 与已有安装不含本改动。
- **待确认**　用户自行安装重新构建的版本后实机确认：搜索窗口排序触发器与「全部来源」同款外观、点击弹出应用内锚定浮层（非系统菜单）、升序/降序箭头高亮和字段名正确、选择后结果重排且搜索框可继续输入、Esc/点外关闭与方向键/Enter 可用；录屏工作台六个下拉框外观与浮层一致、选择正确保存并生效、录制中麦克风设备提示保留、菜单可键盘/点外/Esc 关闭，离开页面不残留。深色与高对比主题效果待确认。

<a id="local-search-appearance-setup"></a>
## 2026-12-18 23:00 · 本地搜索外观反馈并入 0.9.3 x64 Setup

按用户「构建setup安装包」要求制包，版本仍为 0.9.3。未运行测试/CI、未安装或启动应用、未推送。

- [0.9.3 安装包](../dist/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · `2026-12-18 23:00` · **34,613,623 字节** · 未签名；SHA-256 `911a4860d8bec1cf2c05eef549280e29d22f92132954b9c44f2fcf1b98ad7acb`，与校验文件一致；ProductVersion 0.9.3 / FileVersion 0.9.3.0。
- 源码 `54b5627`（程序源码 `ff5f01b`，含上节本地搜索窗口外观改动）。按锁文件离线 Release 重新编译 `highlighter-native`（22:59:38，36,585,984 字节，既有 29 条未使用警告、`local_search.rs` 无新警告）；Cargo 判定 `highlighter-host`、`highlighter-battery`、`selection-toolbar` 与独立工作区 `highlighter-ocr` 为最新，沿用既有 Release 产物；两条 `cargo build --locked --offline --release` 均退出 0。运行 `pwsh -NoProfile -File tools/setup/build.ps1 -VerifyPayload` 成功：7-Zip 解包核对 **16 项载荷哈希** 通过，第三方声明 **294 个 crate、213 份去重文本**，成品摘要与校验文件一致。
- 制包前已核对 22:36 旧包（34,605,885 字节，SHA-256 `982679025bb70d6be29110d60d04c737cb021d702b934fb6806de2d7a88a7e59`）与同名校验文件，并原样移存 `dist/history/0.9.3-d1efd20/`。
- **待确认**　新包未安装、未实机验证；需用户自行安装后确认搜索窗口输入框右侧关闭叉已移除（Esc 仍可关闭、输入后清空按钮保留）、排序只显示当前字段名和上下双箭头高亮且点击仍可切换八种排序；上节记录的其余搜索窗与既有功能实机项仍待确认。

<a id="local-search-appearance"></a>
## 2026-12-18 · 本地搜索窗口外观反馈（源码；后已随 23:00 Setup 入包）

**用户截图反馈**　搜索窗口输入框右侧的关闭叉（红框）需移除；底部带边框的「按修改时间降序 ▾」排序按钮不美观，要求只保留「修改时间」四字，并用排序图标的上、下箭头高亮区分升序与降序。版本仍为 0.9.3。

- `ff5f01b`　[本地搜索面板](../apps/ui/src/local_search.rs)：顶部栏移除 `local-search-close` 关闭按钮及多余间距，搜索框占满整行；Esc 层叠关闭、失焦隐藏与 60 秒回收路径不变，输入非空时的框内清空按钮保留。
- 同提交　底部排序控件去掉边框、底色、下拉三角与「按修改时间降序」整句，改为当前排序字段名（默认「修改时间」）后接从上、下两个 Segoe Fluent Icons 尖角箭头（ChevronUp / ChevronDown）叠成的排序图标；`*-asc` 高亮上箭头并淡化下箭头，`*-desc` 反之。点击仍打开原有八种排序菜单；切换为名称、路径、大小排序时字段名随之显示「名称」「路径」「大小」，方向同样由箭头高亮区分。无障碍标签保留「排序方式」并加当前排序的完整说明；沿用现有三语词条，未新增文案。
- **检查范围**　`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（29 条既有未使用警告，本文件无新警告），`git diff --check` 通过。未运行单测、UI 自动化或其他测试，未启动应用、未实机截图、未制包或推送；22:36 的 0.9.3 Setup 与已有安装不含本改动。
- **待确认**　用户实机确认关闭叉已移除（Esc 仍可关闭、输入文字时清空按钮仍在），排序文字只保留当前字段名且升序时上箭头高亮、降序时下箭头高亮；切换名称/路径/大小排序后字段名与箭头方向正确，点击仍能选择原八种排序。

## 2026-12-18 22:36 · 含本地搜索闪退修复的 0.9.3 x64 Setup

按用户「构建setup安装包」集中制包，版本仍为 0.9.3。未运行测试/CI、未安装或启动应用、未推送。

- [0.9.3 安装包](../dist/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · `2026-12-18 22:36` · **34,605,885 字节** · 未签名；SHA-256 `982679025bb70d6be29110d60d04c737cb021d702b934fb6806de2d7a88a7e59`，与同名校验文件一致；ProductVersion 0.9.3 / FileVersion 0.9.3.0。
- 源码 `d1efd20`（文档 `8966948`），包含上文本地搜索面板渲染闪退修复。锁定依赖离线 Release 构建 `highlighter-native`、`highlighter-host`、`highlighter-battery`、`selection-toolbar`（`paste-lab`）以及独立工作区 `highlighter-ocr`（`--manifest-path apps/ocr/Cargo.toml --target-dir target`）；native 有既有 29 条未使用代码警告。
- `pwsh -NoProfile -File tools/setup/build.ps1 -VerifyPayload` 成功：7-Zip 解包核对 **16 项载荷哈希** 通过，第三方声明 **294 个 crate、213 份去重文本**，成品摘要与校验文件一致。未签名；FFmpeg/Everything 未内置，发布源与签名证书未落实。
- 制包前已核对旧 22:15 包（SHA-256 `42da59c2dc00b85a5821efd8086f9ccc44ffb76f0e0cff975afacf2752036d18`，34,617,743 字节）并原样移存 `dist/history/0.9.3-1c3310a/`。
- **待确认**　新包未安装、未实机验证；需用户自行安装后按[本地搜索闪退验收表](local-search-crash-handoff.md#修复完成的判断标准)确认首行/新结果与图标重绘、超过 30 条分页、切换排序/分类/匹配路径、快速改词/清空/零命中/失败及选择/预览/拖放，并继续确认此前导航、样式、录屏等实机项。下节修复轮的“未编译、未入包”为当时状态。

## 2026-12-18 · 本地搜索面板有结果时闪退（源码修复；后已随 22:36 Setup 入包）

**用户实机反馈**　独立本地搜索面板输入搜索词后显示「搜索中」，稍后窗口退出。19:55 与 22:15 两版 0.9.3 的三份崩溃转储指向同一处：`Search::render` 持有 `&mut self` 时，`render_row` 又通过 `weak.upgrade()` 与 `view.read(cx)` 重读正在更新的 `Search` 实体，触发 GPUI 0.3.0 double lease panic。版本仍为 0.9.3。

- `d1efd20`　[独立搜索面板](../apps/ui/src/local_search.rs)：`render_row` 改为接收当前 `&Search` 与 `WeakEntity<Search>`，直接使用借入状态，移除同步构行时的弱引用升级与实体读取；`Search::render` 保留 `ensure_icons(loaded, cx)` 后以 `render_row(self, &weak, index)` 构建可见行。弱引用仅保留给按下/拖出/松开/单击/双击与「打开所在目录」「复制文件」「复制路径」的后续事件回调。每页 30 条分页与滚动追加、Shell 图标缓存、高亮、选择、拖放、预览、空态/错误/等待分支均保持原样；未改 Everything 协议、超时、等待动效或窗口回收，未改其他文件。
- **检查范围**　仅做源码静态核对与 `git diff` 检查：确认 `render_row` 的唯一调用处传入 `self`，同步构行路径内不再有 `weak.upgrade()` 或 `view.read(cx)`，行内回调仅捕获各自的弱引用克隆与复制数据，零条/非零条显示分支仍在。按本轮授权未编译、未运行单测/UI 自动化/全仓测试、未启动应用、未安装、未打包或推送；编译结果与实机表现均未确认。22:15 的 0.9.3 Setup 及已有安装不含此修复。

**实机待确认**　待用户自行安装含 `d1efd20` 的版本后，按[崩溃交接验收表](local-search-crash-handoff.md#修复完成的判断标准)确认：先搜一条已知命中再换词时，首行与新结果可显示、等待提示消失且窗口可继续输入，图标返回后的重绘不退出；超过 30 条时首批正常，滚动或向下选中可到第 31 条，切换排序/分类/匹配路径仍显示结果；快速改词、清空、零命中与查询失败仅显示最新查询并可再次输入；单击、上下键、空格预览、Esc 逐层关闭以及打开、定位、复制路径/文件和拖出文件仍作用于对应行。未确认前不记为实机已修复。

## 2026-12-18 22:15 · 导航改造版 0.9.3 x64 Setup

按用户要求集中制包。首次编译发现搜索结果的外部点击事件缺少类型标注、深色模式判断仍按旧的三元组读取主题。在 `1c3310a` 修正后，五个 Release 程序均完成锁定依赖离线构建。主窗编译仍有 29 条未使用导入和代码警告。安装脚本解包核对全部 16 项文件哈希，另核对了成品版本、签名状态和 SHA-256。见[安装包与旧包归档](handoff.md#最近交付和安装说明)。本次未执行测试、CI、安装、启动应用或性能采样。下文的未编译及未制包状态截至各批次开发时。

<a id="navigation-followup"></a>
## 2026-12-18 · 样式、搜索和动效续批

接续 `febb8d2`，本批源码至 `53c87bb`。仍为 0.9.3 源码，未改安装目录、启动参数、数据格式、原版工程或现有安装包。未编译、运行测试、启动应用、采样或打包。证据限于源码阅读和 Git 差异检查。下方首批记录中的“下一批开发”对应本节。

|范围|本批实现|约束与取舍|
|---|---|---|
|[Ctrl+K](../apps/ui/src/home/search.rs) · M10|模型编辑、默认参数、录屏工作台与编辑器、用量、图库、本地搜索设置共用布局完成后的定位。录制和文件搜索按字段拆分别名，保留三语和旧路径。命中后 90 ms 进入、停留 1800 ms、120 ms 消退。|只展开需要的区域，不启用统计、不自动选项目、不执行清空或录制。缺少供应商、模型、独立音轨或授权时标出前置操作或原因。快速切页使旧定位失效。减少动态时静态标记 1800 ms。|
|[面板](../apps/ui/src/palette.rs)和[输入](../apps/ui/src/input.rs) · M01–M02|剪贴板、划词结果、本地搜索、文档、二维码、审阅和拆分等界面复用主题、选中态、焦点与语义色。共用按钮悬停进入 80 ms、离开 60 ms。用量明细及单价表统一行高，窄窗可横向滚动。|原图、标注、用户选择的颜色保留。按下、松开和键盘焦点立即更新，系统高对比下保留轮廓。|
|[按需动效](../apps/ui/src/motion.rs) · M03–M09|主页面 120 ms、分区 100 ms、抽屉及模态 140/90 ms、应用内菜单 100/70 ms。主窗开关 110 ms。供应商、用量来源和单价展开短淡入，收起时标题提示 110 ms。|采用透明度过渡。高度不定的区域直接完成布局。关闭时立即释放内容与交互，只保留短暂背景轮廓。原生菜单、确认框和文件对话框遵循系统。每窗合并下一帧通知，单帧至多接纳 8 个过渡请求，失活、超额或减少动态时直接显示当前结果。|
|[本地搜索](../apps/ui/src/local_search.rs)、[剪贴板](../apps/ui/src/clipboard/updates.rs)、[录制历史](../apps/ui/src/home/recording/workbench.rs) · M11–M12|排序或路径匹配切换后按文件路径恢复已加载范围内的选中项。剪贴板按记录 ID 标记筛选、跳转、置顶或移除后的落点。图库、录制历史、用量排序和工具栏拖放在数据变化后短暂标出更新处。|列表只用局部底色或轮廓 100 ms。普通滚动和后台到达不逐行播放。超出已加载范围时不强行加载全部结果。拖动实时跟手。|
|[保存](../apps/ui/src/home/models.rs)、[删除](../apps/ui/src/home/shots.rs)和[进度](../apps/ui/src/home/usage/view.rs) · M13–M16|供应商与模型、剪贴板设置、分类、翻译服务、录屏设置、模型单价等由写入结果触发回执，100 ms 进入、1800 ms 停留、100 ms 退出。图库单条删除成功后按文档 ID 淡出 90 ms，同时开始读取新列表。用量、图库、文件搜索、录制信息和二维码等短任务延迟 150 ms 展示占位。已知扫描进度 80 ms 插值。|错误保留，部分成功不显示整批成功。多选一次更新，剪贴板移除直接标记保留项。录屏、视频、取色、选区和外设读数沿用实际时序。没有增加后台轮询。|

**待授权验收**　按[原入口矩阵](navigation-redesign/entry-matrix.md)、[条件入口](navigation-redesign/surfaces.md)和[验收表](navigation-redesign/implementation.md#3-验收方法和通过条件)逐项留证。以下是本批重点，均未执行。

1. 在三语、窄窗和不同 DPI 下用 Ctrl+K 搜“自定义请求头”“模型 ID”“录制窗口”“麦克风音轨”“趋势指标”“清除数据”。目标须可见，二次 Enter 不得触发清空。覆盖无模型、未授权、导出中、连续切页和输入法组字。
2. 打开筛选、搜索结果、图片菜单、供应商弹窗和图库预览，核对外部点击不穿透、Esc 退回、焦点可见、关闭后无残留命中区域。分别检查浅色、深色、高对比、禁用、等待、空、失败、部分失败、重试和成功。
3. 按路径和 ID 核对重排，检查单条删除、取消、多选部分失败、单价写入失败以及等待中离页。系统或应用减少动态时不应有位移或渐变，静态结果和错误说明保留。正常模式按刷新周期 T 测首响和活动帧，目标首响 p95 ≤80 ms，活动帧间隔 p95 ≤1.25T，超过 2T 的比例 <1%，空闲无连续请求帧。

<a id="navigation-implementation"></a>
## 2026-12-18 · 主窗导航和样式首批开发

用户要求按[方案](navigation-redesign/README.md)开始开发。基线为 0.9.3 源码 `ad4f142`，设计稿和审计在 `13de506`。以下是本地源码改动，没有改变已安装版本或 19:55 的安装包。未编译、运行测试、启动应用、采样或制包。当前证据限于阅读源码和 Git 差异检查。

|范围|已写入源码|保留的行为和边界|
|---|---|---|
|[主窗与设置](../apps/ui/src/home/navigation.rs) · P0 / P1|工作区 3 项、工具 2 项、概览 2 项，底部固定设置。设置同窗替换目录，分应用、工具、智能服务、维护，共 14 页与 2 个定位链接。宽度低于 800 逻辑像素用抽屉，支持上下、Home、End、Tab 和 Esc。|剪贴板历史和本地搜索直接开面板。录屏参数与用量设置复用工作区，提供返回设置。编辑视频时隐藏目录和跨页返回。保留内部页号和宿主快捷键编号。|
|[快捷操作](../apps/ui/src/home/chrome.rs)和[搜索](../apps/ui/src/home/search.rs) · P0 / P3|26 个原命令按任务重排，划词呼出只录键。Ctrl+K 兼容旧名称和组合词，区分页面、命令、设置、快捷键和跨页定位。首批 12 条，可展开其余结果。录屏与翻译代理按宿主状态显示动作。|搜索结果不代执行、授权或确认删除。录屏导出时拦截跨页搜索。复用宿主录制状态变化通知，无新增常驻轮询。保留游戏模式下退出全部贴图穿透的入口。|
|[设置](../apps/ui/src/home.rs) · P2a / P2b|拆分外观与语言、启动与托盘、快捷键、截图与保存、贴图、文字识别。模型页集中 AI 和翻译开关。剪贴板按内容、隐私、容量、保存、状态和清理分区。翻译代理、数据与备份、诊断与重置独立。|剪贴板仍显式保存。离开备份页清密码和单文件预览。清空截图历史统一到图库，按确认前的全库快照操作，明确提示包含未显示项，选中删除单独处理。|
|[配色](../apps/ui/src/tones.rs)与[过渡](../apps/ui/src/motion.rs) · P4 / P5|复用浅深色、系统高对比和自定义主色。调整按钮、焦点、开关、输入框与浮层。页面进入 120 ms，设置区、菜单、部分反馈 100 ms，抽屉和延迟截图弹窗 140 ms，采用三次减速。开关 110 ms，平滑起止，支持反向切换。|保留已存主题、圆角与皮肤。高对比优先系统配色。「减少动态效果」默认跟随 Windows，可选始终减少。本机 `ReduceMotion` 随恢复默认清除，未加入备份白名单。原生菜单交给系统。|
|[文案](../crates/platform-win/src/locale/navigation.rs)和[使用说明](tools-guide.txt) · P6|调整导航、托盘、快捷操作、相关提示的简中、英文和繁中名称。指南按新入口更新。|旧名仅用于兼容查找。版本号和既有安装包保持不变。|

**下一批开发**　集中补齐模型、录屏等动态内容的逐控件聚焦和不可用原因。继续迁移独立面板、表格、弹窗的焦点与加载、空、错误状态，按[动效表](navigation-redesign/visual.md)补齐列表操作、收起退出、保存与删除反馈。保留原生确认和真实业务时序。用量统计关闭自动刷新与撤回授权仍是不同问题，本次没有新增撤权行为。

**待授权验收**　按[验收表](navigation-redesign/implementation.md)对照[旧入口](navigation-redesign/entry-matrix.md)和[条件入口](navigation-redesign/surfaces.md)逐条核对。重点覆盖三语、窄窗与多屏、加载中切页、备份密码清理、游戏模式恢复贴图、筛选后删除范围、录屏导出保护、高对比和减少动态效果。完整可达性、视觉结果和帧时间尚未确认。

<a id="peripheral-battery-repair"></a>
## 2026-12-18 · 修复外设电量空白并在副屏验证

**用户实机反馈**　用户安装 17:31 的 0.9.3 后反馈一个外设也没读到。本次授权在副屏实机操作验证。

**复现和修复**　已安装的读取器在一次读取中约 38 毫秒便以 `0xc0000005` 退出，未输出任何设备。Misiom 音频接口枚举使用 `calloc` 时缺少标准库声明，MSVC 在 x64 上截断了返回地址。补齐声明并将隐式函数声明作为构建错误。主窗发现读取器在首条 HID 结果之前异常退出时，用剩余读取时间回退到原生 HID。正常读取、已返回结果或到达时限时不额外扫描。

迈从 A7 V2 Ultra+ 在同一次状态请求上连续读会得到无效回显。当前对该型号逐次请求状态，继续核对前后在线状态和两份连续有效结果。按 USB 标识和产品名排除与接收器共用编号的 MagDock 底座，避免等待底座响应。长名称最多显示两行，首次进入分批展示，刷新过程中维持上一批卡片，完成或超时后只保留本次结果。

**副屏实机确认**　直接启动本次 Release 的独立主窗，在副屏点击「设备电量」并手动刷新。点击后 446 毫秒的画面已有 K87S 键盘约 30%，763 毫秒的画面另有 A7 V2 Ultra+ 鼠标 64%，此时读取已结束。刷新期间两张卡片仍在，刷新后显示一致。这是当次画面观察时间，未做基准测试。单独打开主窗未通过托盘宿主启动，出现了托盘暂时无响应的提示。未替换已安装程序或退出用户托盘。

**未确认和交付**　Windows 能识别大疆 USB 接收器，但 `MI_06` 状态接口的错误码为 28，未绑定 WinUSB。页面给出接口提示，未读到发射器电量，未修改驱动。其他型号未逐一实测。已交付 [19:55 版 0.9.3 安装包](handoff.md#最近交付和安装说明)，用户安装后的结果待确认。

<a id="peripheral-battery-union"></a>
## 2026-12-18 · 外设电量合并两套协议来源

用户要求取两个仓库所支持设备的并集。已有紧凑圆环、名称和类型保持不变。原来按少量型号编写的 HID 路径保留为独立读取器缺失时的回退。

| 本地提交 | 已改源码 |
|---|---|
| `65949f3` | [独立读取器](../apps/battery-reader/README.md)纳入 [Octans 协议表](https://github.com/s0ng1v/Octans/blob/b10bd62942f56a7d76ed52123fd832ada8dccb61/engine/prototable.h)和各协议族的请求与解析代码，以及 [X-Battery 后端注册表](https://github.com/youmikk/X-Battery/blob/f625d449e2becc048fb59c9f2f40f23a80ae8b72/src/backends/mod.rs)中的专用适配、通用只读表、标准 HID、蓝牙路径。两份表分别有 823 条 OCTANS_PROTO 和 686 条 ProtoEntry 定义，存在交叉、不同接口和同协议变体，不能相加推算设备数。 |
| `bc991b6` | [主窗读取入口](../crates/platform-win/src/battery/extended.rs)只在请求时启动同目录读取器，接收有界结果流，按容器标识在内存中保留最多 32 条成功路线提示。Windows 蓝牙、DJI WinUSB 和 XInput 仍独立运行。XInput 只读电量，不读按钮，保留原始格数。 |
| `d771c07` | [安装脚本](../tools/setup/build.ps1)纳入读取程序、对应源码压缩包及许可，安装、旧目录迁移、升级回滚和卸载遵循载荷所有权检查。 |

**性能边界**　共用 HID 枚举，每轮最多 128 个接口，最多三个 HID 工作线程，按物理设备分组。专用读取、通用表与标准 HID 依匹配结果回退。蓝牙耳机只在匹配后限时等待异步样本。首批读数先显示，读取预算 1.2 秒，页面等待上限 1.5 秒，15 秒内再次进入复用现有结果。超时保留已返回的读数，刷新仍会重新确认设备。这些是代码参数，实际耗时未测。

**边界和待确认项**　没有引入上游控制入口、固件更新、未知设备的主动试探、自定义规则、常驻监听或托盘程序。部分接口必须发送状态请求或短暂使用接收器转发，易触发灯效的接口保留保护逻辑。被动推送、休眠、蓝牙广播稀疏、接收器被占用或驱动超时都可能造成单次读取缺项。两个仓库的源码路径已合入，尚未确认各型号等效覆盖，迈从型号及 DJI Mic Mini 2 连接方式仍未确认。沿用 0.9.3，本轮遵守项目约定，未编译、测试、启动、安装或打包。现有 16:17 安装包不含本轮实现。

<a id="recording-flicker-mp4"></a>
## 2026-12-18 · 录屏标注、播放、结束交互与 MP4 原片

**用户实机反馈**　录制中标注会闪烁，播放时也有闪烁。录制结束进入编辑器后仍有置顶工具条。用户要求将默认原片从 WebM 调整为 MP4。现有反馈未区分原片已录入的闪烁和内置预览造成的闪烁，分别处理两条路径。

| 范围 | 源码改动 |
|---|---|
| 实时标注 · `bb13b8e` | [标注层](../apps/host/src/recording/ink.rs)原来在可见窗口先填透明色，再逐笔重画。改为按需创建并复用一张录制范围大小的位图，离屏合成后一次复制到窗口。画笔更新末段，拖动形状时覆盖新旧轮廓和箭头，撤销与清空仍整层更新。退出标注层时释放位图和设备上下文。 |
| 内置预览 · `d5037ff` | [读取线程](../apps/host/src/recording/projects.rs)解码后只保留最新完整 BGRA 帧。[编辑器](../apps/ui/src/home/recording.rs)直接用 RenderImage 显示，替换后释放旧图。同一项目跳转、开始播放和切换片段时保留上一帧直至新画面就绪，读取失败或离开项目时清除。 |
| 完成录制 · `d1f38f2` | [控制条](../apps/host/src/recording/controls.rs)在保存期间仍显示状态。完成或部分保存后先销毁标注层、边框、定时器和控制条，再打开本次项目。索引异常转到工作台。部分保存或音轨警告随对应项目显示。失败、取消和丢弃保留短时提示。 |
| 原片格式 · `517634e` | [录制引擎](../apps/host/src/recording.rs)全屏、区域和窗口用 libx264 编码 H.264，标准、高、极高画质分别用 CRF 28、23、18。[有声合并](../apps/host/src/recording/audio.rs)使用 AAC。录制时写分段 MP4，结束后复制视频流封装为普通 MP4。无声重新封装失败时保留已写完的分段 MP4。临时目录内完成封装后再移到最终路径，同名文件不会被替换。 |

**兼容范围**　新中断素材 `video.mp4.part` 恢复为 MP4，旧 `video.part` 仍按 WebM 恢复。只恢复已落盘的可用内容。分段写入有助于中断恢复，部分播放器对分段文件的兼容性较差，正常保存时优先转为普通封装。参见 [FFmpeg 分段说明](https://ffmpeg.org/ffmpeg-formats.html#Fragmentation)。历史识别两种格式的录屏文件名，排除导出副本。编辑器原本默认导出 MP4，保留 WebM、GIF 选项及已有项目的导出设置。已有视频文件内容未改动。

**交付与确认**　0.9.3 源码，未更新 16:17 安装包或当前安装。仅查阅源码和检查差异，未编译、运行测试、启动应用、调用本机 FFmpeg、打包或推送。新录制的屏上标注、原片回放与内置预览是否仍闪烁，MP4 音画同步、播放兼容性和进入编辑器时浮层是否清除均待用户实机确认。

<a id="peripheral-battery-multibrand"></a>
## 2026-12-18 · 多品牌外设电量（`dbb3f60`，源码未入包）

用户要求参考 [Octans 的协议表](https://github.com/s0ng1v/Octans/blob/b10bd62942f56a7d76ed52123fd832ada8dccb61/engine/prototable.h)和 [X-Battery 的适配说明](https://github.com/youmikk/X-Battery/blob/f625d449e2becc048fb59c9f2f40f23a80ae8b72/docs/COMPATIBILITY.md)，将接收器识别扩展到多个品牌。以下范围是源码中已实现的匹配和解析路径。各品牌均限相应型号、接口、固件及连接方式，未覆盖两个项目的完整清单。

| 设备 | 读取范围与限制 |
|---|---|
| [标准 HID](../crates/platform-win/src/battery/hid/standard.rs) | 参照 [Battery Strength](https://github.com/youmikk/X-Battery/blob/f625d449e2becc048fb59c9f2f40f23a80ae8b72/src/backends/standard.rs)，读取描述符明确声明的 `06:20` 字段。按逻辑范围区分百分比、档位及换算值。跳过电源和电池系统集合。 |
| [罗技 HID++](../crates/platform-win/src/battery/hid/logitech.rs) | 对照 [Octans HID++](https://github.com/s0ng1v/Octans/blob/b10bd62942f56a7d76ed52123fd832ada8dccb61/engine/hidpp.c) 与 [X-Battery Logitech](https://github.com/youmikk/X-Battery/blob/f625d449e2becc048fb59c9f2f40f23a80ae8b72/src/backends/logitech.rs)。按接收器槽位分别查询，最多六个。检查地址、功能、请求标识和响应状态，读取电量、名称与类型。短报告可读部分旧版寄存器。只在非充电状态采用放电曲线估算。 |
| [鼠标](../crates/platform-win/src/battery/hid/profiles/mice.rs) | 部分 VGN、ATK、VXE、Scyrox、HECATE 等 [CompX](https://github.com/youmikk/X-Battery/blob/f625d449e2becc048fb59c9f2f40f23a80ae8b72/src/backends/compx.rs) 鼠标，另有 [Razer](https://github.com/youmikk/X-Battery/blob/f625d449e2becc048fb59c9f2f40f23a80ae8b72/src/backends/razer.rs) 91 字节接口、雷柏 MT760、赛睿 Rival 3 与 Aerox、HyperX Haste 2、部分 Glorious 与雷神。 |
| [键盘](../crates/platform-win/src/battery/hid/profiles/keyboards.rs) | 部分 VGN / VXE、狼蛛 F87ProV2D、黑爵 AK980 PRO、Keychron、iKBC、Alienware、赛睿 Apex Pro，以及支持[电量扩展的 VIA / QMK 键盘](https://github.com/youmikk/X-Battery/blob/f625d449e2becc048fb59c9f2f40f23a80ae8b72/src/backends/via_keyboard.rs)。按设备名、接口号和报告长度区分共用产品编号的键盘。 |
| [耳机](../crates/platform-win/src/battery/hid/profiles/audio.rs) | 部分 [Arctis 7+、Nova 3 / 5 / 7](https://github.com/youmikk/X-Battery/blob/f625d449e2becc048fb59c9f2f40f23a80ae8b72/src/backends/steelseries.rs)、罗技 PRO X 2、Astro A50、Audeze Maxwell、HyperX Cloud III S、狼蛛、西伯利亚、VGN 等。[雷柏部分 VT 鼠标、Sony PULSE 3D 和 JBL Quantum 910](../crates/platform-win/src/battery/hid/passive.rs) 只等当前状态报文，短时间内未上报时可能没有读数。 |
| [手柄](../crates/platform-win/src/battery/hid/gamepad.rs) | 按 [DualSense](https://github.com/youmikk/X-Battery/blob/f625d449e2becc048fb59c9f2f40f23a80ae8b72/src/backends/sony.rs) 与[其他设备的只读报文](https://github.com/youmikk/X-Battery/blob/f625d449e2becc048fb59c9f2f40f23a80ae8b72/src/backends/readonly_table.rs)解析 DualSense / Edge、DualShock 4、Switch Pro 和 Joy-Con，不切换手柄模式。另用 [XInput](../crates/platform-win/src/battery/xinput.rs) 读最多四个无线手柄槽位。该接口不提供型号与设备容器，名称显示槽号，无法可靠合并与蓝牙重复的读数。 |

[HID 枚举](../crates/platform-win/src/battery/hid.rs)每轮只取一次当前接口列表。先读描述符，再按用途、收发长度、报告 ID 和具体协议条件筛选。相同设备的私有接口无法唯一判定时跳过私有查询。有独立标准电量字段时可以回退。只发送设备身份、能力、状态或电量查询，不改配对、灯光、DPI、按键和工作模式。

[页面](../apps/ui/src/home/battery.rs)并行接收 HID、DJI、蓝牙和 XInput 四路结果。HID 按设备分批回传，最多三个接收器并发，进度通道最多缓存八批。按 Windows 容器合并不同来源，保留同一接收器的多个配对槽位。原生档位显示实际分母，估算值前加「≈」。保留 15 秒缓存、每路 1.2 秒预算和 1.5 秒页面等待上限。用户点刷新可跳过缓存。无常驻轮询，限时结束后保留本轮已到达的读数。系统调用可能超时返回，实机速度未测。

仅做源码核对、格式整理和 Git 差异检查。没有编译、测试、启动应用、读取本机设备、打包或推送。现有 0.9.3 Setup 仍是 `7bac605` 的圆环版。型号识别、重复显示、电量准确性和速度待确认。

<a id="peripheral-battery"></a>
## 2026-12-18 · 工具箱里的设备电量

用户反馈原版加载需十几秒，要求重新接入只读外设电量页，优先迈从和 DJI Mic Mini 2。具体型号、固件和连接方式未确认。本轮仅使用公开项目的协议资料和 Windows 接口，未查看原版电量实现，未引入外部程序或驱动。

- `13ed954` 在 [platform-win](../crates/platform-win/src/battery.rs) 分别读取迈从、大疆、蓝牙。仅在匹配的迈从管理接口上发送固定的型号、状态或电量查询，不修改外设配置。无可用读数时显示「未上报」或跳过无法确认的设备。
- `54870ec` 在[主窗](../apps/ui/src/home.rs)工具箱新增第 13 个一级入口，页号 12。支持 Ctrl+K 搜索、三语、长名称悬停和紧凑布局。
- 按用户要求将横条改为圆环。圆心显示百分比，只有格数的设备使用七段圆环与实际格数，缺少读数时显示「未上报」。下方依次显示名称和类型。卡片按可用宽度自动换行，按默认 1024 逻辑像素窗宽估算，普通布局每行 5 台，紧凑布局每行 6 台。绘制时跳过可视区域外的圆环。
- [页面](../apps/ui/src/home/battery.rs)按需在后台分三路读取，各路独立更新。主窗内保留一批结果，进入页面或窗口重新激活时，距上次请求不足 15 秒直接复用。手动刷新可跳过缓存。没有轮询、额外进程、设备历史或落盘。离页后本次请求可以收尾，不安排下一轮。
- 单个迈从接收器的查询预算为 320 毫秒。每路读取预算 1.2 秒，页面用 1.5 秒的一次性定时器结束等待，超时的来源清除旧读数并提示，迟到结果丢弃。系统调用本身可能更慢，同一路未返回前不再派发。以上是代码限值，实际耗时未测。

| 读取路径 | 本次接入范围和限制 |
|---|---|
| [迈从 HID](../crates/platform-win/src/battery/mchose.rs) | 按 [Octans 的接口表](https://github.com/s0ng1v/Octans/blob/b10bd62942f56a7d76ed52123fd832ada8dccb61/engine/prototable.h)和 [X-Battery 协议笔记](https://github.com/youmikk/X-Battery/blob/f625d449e2becc048fb59c9f2f40f23a80ae8b72/docs/PROTOCOLS.md)核对 VID/PID、用途、报告 ID、长度与[回包字段](../crates/platform-win/src/battery/mchose/reports.rs)。覆盖部分 A5/A7、G3、K7、V7 鼠标，QHW、GLW、BY 键盘及 V9、X9、R9 耳机。共享接收器有额外的产品名或型号限制，未匹配时不发送通用探测命令。并非全系列适配。 |
| [DJI Mic Mini 系列](../crates/platform-win/src/battery/dji.rs) | 参照 [Mic Mini 2 的协议说明](https://github.com/lanaswbj/Dji-mic-mini-2-control/blob/main/PROTOCOL.md)和 [Windows 读取记录](https://github.com/hogancv/dji-mic-mini-monitor/blob/main/docs/PROTOCOL.md)。仅当 `2CA3:4011` 的 `MI_06` 已使用 WinUSB 时读取 `0x86` 输入端点。校验 v2 状态帧长度、CRC、连接掩码和发射器编号。TX1、TX2 分别显示 1–7 格剩余电量。缺少型号广播时显示系列名称。没有读取音频、接收器或充电盒电量，不装驱动。 |
| [蓝牙外设](../crates/platform-win/src/battery/bluetooth.rs) | 按 [HaloBattery](https://github.com/HeyOkay/HaloBattery/blob/3c325277767f73c5fe8ed639d0428bb901940454/src/HaloBattery.Core/Transport/PnpCfgMgr32.cs) 的总线筛选和 [Wireless Device Battery Monitor](https://github.com/krisgfx9/Wireless-Device-Battery-Monitor/blob/2c90c5c0b35dce82df7c3b0258453d1f63767e13/src/drivers/generic.cpp) 的容器聚合方式，读取 Windows 维护的设备属性，过滤已知断连节点。系统缓存可能滞后。未主动建立蓝牙连接。 |

**交付情况**　2026-12-18 16:17 按用户要求将 `7bac605` 的圆环卡片和外设读取模块纳入 [0.9.3 Windows x64 安装包](handoff.md#最近交付和安装说明)。离线 Release 构建完成，用量页有 30 条未使用代码等警告。安装包内 14 项文件与成品 SHA-256 均已核对。未运行测试或 CI，未读取本机外设、启动应用、安装或推送。具体设备能否识别、读数准确性、首次加载时间和实际布局均待用户确认。

<a id="recording-editor-alignment"></a>
## 2026-12-18 · 录屏工作台、录制中交互与剪辑体验

本轮以原版工作区的工作台、控制条、编辑器、时间线和导出逻辑为只读参照。以下是 `4a4d692` 之后至 `40f4adf` 的本地源码进度。版本仍为 0.9.3，未更新安装包。

| 环节 | 已接入的源码行为 | 主要入口 |
| --- | --- | --- |
| 录制前 | 多屏需要明确目标，参数随宽度排列。手动检查麦克风电平最多 5 秒，不创建音频文件。切换设备、开始录制或离开时结束检查。 | [工作台](../apps/ui/src/home/recording/workbench.rs)、[声音检查](../apps/ui/src/home/recording/preflight.rs) |
| 录制中 | 独立控制条把暂停、继续、完成放在外层，更多菜单里可切换本次系统声、麦克风、鼠标高亮和确认丢弃。全屏和区域增加画笔、矩形、椭圆、箭头、颜色、线宽、撤销和清空，右键退出绘制。 | [控制条](../apps/host/src/recording/controls.rs)、[标注](../apps/host/src/recording/ink.rs) |
| 录制后 | 历史「播放」直接在编辑器播放，「编辑」先暂停。内置画面和声音取自同一个解码进程，预览与导出共用音量和静音设置。可改名、重新录制、定位素材、播放原片、贴出不超过 900 万像素的原片帧。 | [编辑器](../apps/ui/src/home/recording/editor.rs)、[声音](../apps/host/src/recording/audio.rs) |
| 时间线 | 最多保留 20 段。支持拆分、联动相邻分割点、精确输入、逐段定位、删除、恢复和 64 步裁剪撤销。播放跨过已删除区间，相邻片段共享解码。编辑约 850 毫秒后保存草稿，离开时尝试保存，发现项目已变更则拒绝覆盖并提示。 | [时间线](../apps/ui/src/home/recording/timeline.rs)、[项目](../apps/host/src/recording/projects.rs) |
| 停顿 | 可按需分析画面静止片段，逐条移除。另可按原片音频一键剪除静音，阈值 −35 dB、最短 700 毫秒、相邻间隔至多 250 毫秒、两端各留 180 毫秒。结果不得覆盖分析期间的新裁剪。分析支持取消，日志上限 4 MiB，声音分析上限 20 秒，画面分析上限 120 秒。 | [录屏页面](../apps/ui/src/home/recording.rs)、[分析](../apps/host/src/recording/projects.rs) |
| 演示与导出 | 背景预设及自定义颜色、边距、圆角和阴影。手动放大最多 8 段，支持点选焦点、时长、1.25–3 倍及线性或缓入缓出。按保留内容计算预览与导出时段。视频支持 MP4 / WebM、画质、长边限制和帧率，GIF 单独设置长边、帧率，最多保留 60 秒。先写临时成片，成功后另存，支持取消并定位或播放成片。 | [缩放交互](../apps/ui/src/home/recording/zoom.rs)、[媒体参数](../apps/host/src/recording/media.rs) |

**与原版仍有差异**　编辑器为主窗内全宽视图。实时绘制未覆盖窗口录制。没有指针与快捷键事件轨、自动放大建议、点击波纹和快捷键提示叠加。静音分析未结合鼠标活动，可能剪掉无声演示。贴帧取原片，不包含后期画布、缩放或文字。

**验证和交付**　遵照用户要求，仅修改源码与说明，未编译、测试、启动应用、打包或推送。本轮改动尚无实机确认。特别关注多屏缩放下的控制条排除与标注入画、音频设备变化、混音同步、低帧率末帧、跨段定位和各格式实际输出。仍依赖本机 FFmpeg 及对应编码器与滤镜。

<a id="recording-feedback"></a>
## 2026-12-18 · 修复录制范围、控制条、完成提示和工作台布局

用户反馈录制时难以判断范围、录制功能条工作异常、完成提示不明显，屏幕和窗口选取及历史布局偏离原版。以下为 `b5190d0` 之后的本地源码改动。

- `85cf1a5`　[宿主浮窗](../apps/host/src/recording/controls.rs)负责边框、倒计时、用时、暂停、继续、麦克风静音、完成和二次确认丢弃。控制条无法排除捕获时取消启动。成功与部分保存提供查看和定位入口，取消、丢弃和失败分别提示。工作台区域选取异步请求截图。
- `a48f3cf`　[工作台](../apps/ui/src/home/recording/workbench.rs)按原版的模式卡、目标卡、声音、参数、目录和历史分区。窗口列表异步读取，显示器缺失时要求重选。最近和全部共用索引，按类型筛选，每页最多 12 项，最多并行生成两张缩略图。旧文件按录屏命名规则登记，仅允许移除记录。项目重命名不改媒体文件名。
- `f1623e4`　窗口边框跟随目标，暂停及静音后按采集时间过滤积压数据。画面和声音共用有效时钟，持续编码落后时提前结束并提示。停止时限制输入管道阻塞，合并音轨也设有超时。
- `4c131e5`　剪辑页按实时速度静音预览，暂停定位只读取单帧。原片有声播放使用系统播放器。导出取消可在 FFmpeg 未输出进度时生效。
- `d2117ae`　恢复在宿主工作线程执行，工作台读取完成结果。限制编码能力、媒体信息和缩略图的读取时间和大小。
- `75d65a9`　复核已选窗口的句柄、进程及窗口类。最小化时禁用托盘继续命令，新录制完成时保留已打开项目的编辑和导出。录制状态未变时减少工作台重绘。

**交付边界**　当前 0.9.3 Setup 基于 `82a8ca9`，不含上述修复。本轮没有改版号、推送、编译、启动应用、安装、打包或运行测试与 CI。仅按源码追踪并检查 Git 差异。多屏和缩放下边框对齐与成片排除、控制条点击与暂停边界、长录音画同步、保存后唤起和工作台视觉效果均待实机确认。

## 2026-12-18 · 录屏、区域录制与录屏设置页对照原版修复（源码，未入包）

按用户反馈对照原版修复录屏、区域录制与录屏设置页问题，版本号仍为 0.9.3。**未启动应用、未实机录制/播放/丢弃/导出，未打包或推送；未运行测试/CI，仅做离线编译检查。**

- **播放器与导出**：[录屏工作台](../apps/ui/src/home/recording.rs)快捷键仅在标注输入框未聚焦时生效，主页搜索聚焦时跳过录屏页按键处理；标注输入框回车添加标注（IME 组合中不提交）；关闭播放器、切换项目、离开页面、开始录制或删除当前项目素材时取消进行中的导出，旧导出结果按项目 ID 丢弃；导出 `*-export.webm` 不再被最近录制或录制项目自动登记（[recording.rs](../apps/host/src/recording.rs)）。
- **录屏设置与工作台**：[录制设置](../apps/host/src/settings/recording.rs)新增 `last_mode`（display/window/region，旧设置默认 display 并修复非法值）与 `audio_microphone_device_id`；[工作台](../apps/ui/src/home/recording.rs)新增「区域录制」模式（宿主 `RECORD_REGION` 打开截图选区，选区内点击工具栏「区域录制」启动）、保存目录选择/恢复默认目录（`prompt_for_paths`）、麦克风设备下拉（[audio.rs](../apps/host/src/recording/audio.rs) 枚举活动输入设备友好名并按设备 ID 打开 WASAPI 端点，设备缺失提示并保留其余音轨）、搜索目录项与保存位置定位；[录制项目](../apps/host/src/recording/projects.rs)记录并显示模式与分辨率，`recording-projects.json` 用 `MoveFileExW` 原子替换，未取得互斥锁时跳过写回。
- **控制条与倒计时**：[recording.rs](../apps/host/src/recording.rs)状态包新增倒计时秒数，控制条显示倒计时并加宽至 500；新增 `discard()` 与 `RECORD_DISCARD`，控制条「丢弃录制」二次确认后结束编码、删除临时素材且不更新上次成功路径；`meta.txt` 记录模式/分辨率供中断恢复沿用。
- **三语**：[recording.rs 语言表](../crates/platform-win/src/locale/recording.rs)补充新按钮、提示、设备与丢弃文案（简中/英文/繁体）。

**有限检查**　`cargo check -p highlighter-host --lib --bins --offline`、`cargo check -p highlighter-host --lib --tests --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有 30 条未使用代码警告）。未运行单测、实机区域录制/麦克风设备选择/倒计时/丢弃/导出或应用启动。

**未完成 / 待确认**　区域录制从工作台进入后选区/标注提示/隐藏恢复、保存目录切换后最近录制与项目刷新、麦克风设备枚举与按 ID 采集/设备缺失回退、倒计时显示、丢弃录制清理与不更新上次路径、导出取消与项目过滤、项目模式/分辨率记录与旧项目兼容均待实机确认；内置播放器仍为无声帧预览，导出与预览的标注/音频一致性及原版时间线/快捷键提示等完整编辑能力未在本次改动范围内。

## 2026-12-18 · 0.9.3 Setup 重建（源码 `82a8ca9`，未签名，未推送）

按用户「构建setup安装包」指令，在 `82a8ca9` 上重建 0.9.3 Windows x64 Setup。**未启动应用、未安装或运行安装包，未推送；未运行测试/CI。**

- 离线 Release 编译四个入口：`highlighter-host`、`highlighter-native`、`paste-lab --bin selection-toolbar` 与独立工作区 `highlighter-ocr`（`--locked --release --offline`）；OCR 进程源码未变，沿用既有产物。
- 修复 [打包脚本](../tools/setup/build.ps1) 中参数 `$FfmpegManifest` 与内部 `$ffmpegManifest` 的大小写不敏感同名冲突（`[string]` 参数被赋 `$null` 后变为空串并误入 FFmpeg 分支，导致 `collect-notices.ps1` 报 `Invalid FFmpeg attribution data`）；内部变量改名为 `$ffmpegBundleManifest`，默认不随包分支与显式清单分支恢复（提交 `8b37eb2`）。
- 更新 [使用说明](../docs/tools-guide.txt) 中「未入包」等过期描述为已纳入 2026-12-18 重制的 0.9.3 Setup，并重新制包使随包说明与安装包一致。
- 旧 08:55 版 0.9.3 包原样归档到 `dist/history/0.9.3-183a2c6/`；运行 `tools/setup/build.ps1 -VerifyPayload` 生成新包：**32,646,110 字节**，SHA-256 `a4cddb3c2ee1ceb98e6ad7efd5fb296dad30ecc4aaec6887b367b54715a3901c`，ProductVersion 0.9.3；7-Zip 解包核对 **14 项载荷哈希** 通过；第三方声明 **284 个 crate、211 份文本**。未签名；FFmpeg/Everything 未内置，更新源与签名证书未落实。

**未完成 / 待确认**　新安装包未签名，FFmpeg 与 Everything 未内置，更新源与签名证书未落实；未启动应用、安装或运行安装包，全部 P0–P2 行为仍待实机确认。

## 2026-12-18 · P1-4 剩余缺口：标注、鼠标高亮、空闲建议与分轨音频（源码，未入包）

按开发清单回补 P1-4 未完成缺口，版本号仍为 0.9.3。**未启动应用、未实机录制/播放/标注/空闲分析/导出，未打包或推送；未运行 UI/全仓测试、CI、自动化，只做离线编译、宿主定向单测与合成素材的本机 FFmpeg 滤镜语法校验。**

- `82a8ca9`　[录制设置](../apps/host/src/settings/recording.rs)与[录制引擎](../apps/host/src/recording.rs)：新增 `cursor_highlight`（默认关闭）；「鼠标高亮」开关在录制参数中可选，录制中修改只影响下一次；`CursorSpace` 按显示器、窗口 DWM 扩展边框（回退 `GetWindowRect`）或区域选区偏移计算光标帧坐标，每帧送入 FFmpeg 前在 BGRA 帧上绘制黄色圆环/中心点/淡光晕；新增像素与边缘裁剪单测。
- `82a8ca9`　**分轨保留**：[recording.rs](../apps/host/src/recording.rs)与[projects.rs](../apps/host/src/recording/projects.rs)：正常完成或恢复时把实际使用的系统/麦克风分轨 WAV 复制到数据目录 `RecordingTracks/<项目键>/{system,mic}.wav`，项目写入 `system_track`/`microphone_track`（旧项目为空）；删除素材时清理对应分轨与空目录；无分轨时保持整体静音/音量回退。
- `82a8ca9`　**编辑记录与播放器**：[projects.rs](../apps/host/src/recording/projects.rs) 的 `EditData` 扩展分轨静音/音量（默认 100）与 `annotations`（默认空），`save_project_edit_plan` 接收 `ExportAudio` 与 `TextAnnotation` 并校验音量 25–200%、标注 20 条/200 字符/起止/控制字符；[录屏工作台](../apps/ui/src/home/recording.rs)有分轨时显示系统音轨/麦克风音轨各自静音与 50–200% 音量循环，新增标注输入、添加（当前位置起 3 秒）、删除与当前播放位置标注预览；参数区新增鼠标高亮开关；说明、Ctrl+K 搜索与定位同步。
- `82a8ca9`　**空闲建议与导出**：[projects.rs](../apps/host/src/recording/projects.rs) 新增 `suggest_idle_segments`（检查 `freezedetect` 滤镜，`freezedetect=n=0.005:d=<secs>` 分析 ≥min_ms 静止片段，解析 start/end 日志并以探测时长闭合未结束片段）与播放器「分析空闲片段」后台任务、结果列表、设为裁剪起止（跳过空闲并校验区间）；`export_project` 支持分轨 `filter_complex` 混音（48 kHz 立体声、增益、单轨 `alimiter` / 双轨 `amix`+限幅）、全部静音 `-an`、旧项目整体音轨回退；标注 `drawtext` 转义、时间裁剪、字体回退（`msyh.ttc`/`msyhbd.ttc`/`simhei.ttf`/`arial.ttf`）、`-vf` 或与混音合并的 `filter_complex`、GIF 滤镜前置及 `drawtext`/字体缺失提示。
- `82a8ca9`　**三语与单测**：补充 24 条三语新文案（含录制说明更新）；新增标注转义与裁剪时间、音频混音滤镜/音量、`freezedetect` 解析与滤镜名解析、鼠标高亮像素测试。

**有限检查**　`cargo check -p platform-win --offline`、`cargo check -p highlighter-host --lib --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有 30 条未使用代码警告）；`cargo test -p highlighter-host --lib recording:: --offline`：**11 passed / 0 failed**；本机 FFmpeg 8.1.1 对合成素材验证 drawtext 转义、双音轨混音+标注 MP4、单轨混音 WebM、GIF 标注链与 `freezedetect` 命令均成功输出。未运行 UI 单测、实机录制/播放/导出或应用启动。

**未完成 / 待确认**　鼠标高亮在 WGC 画面与窗口 DWM 扩展边框、多屏/混合 DPI、区域选区下的对位与渲染效果，分轨体积与长录复制耗时、真实分轨播放/混音导出，标注在成片中的位置/字号/长文本（导出按单行，换行符替换为空格）与预览一致性，空闲检测阈值/性能与跳过裁剪边界，旧项目兼容及分轨清理均待实机确认。**P0–P2 清单项源码均已接入；等待用户实机反馈与外部资源确认（FFmpeg/Everything 分发资源、更新发布源与签名证书）。**

## 2026-12-18 · P2-3 更新渠道、签名与许可（源码，未入包）

按开发清单完成 P2-3，版本号仍为 0.9.3。**未启动应用、未联网检查更新或运行安装包，未打包或推送；未运行 UI/全仓测试、CI、自动化，只做离线编译、定向宿主单测与许可收集校验。发布源和签名证书/私钥未落实，仓库不包含更新地址或密钥。**

- `b276cc9`　[更新模块](../apps/host/src/update.rs)：更新源偏好 `UpdateSource`（HTTPS、无凭据/参数/片段、≤2048 字节，随备份/重置）；清单 schema 1 校验版本、HTTPS 下载地址、SHA-256、大小（≤512 MiB）、必填签名证书 SHA-256 指纹与说明，拒绝未知字段；WinHTTP 检查无重定向/Cookie/认证，清单上限 64 KiB；数字版本比较，仅更高版本提示更新。
- `b276cc9`　**续传与校验**：安装包下载到数据目录 `updates/Highlighter-Native-Setup-<version>-x64.exe`，先写 `.part`，已有部分文件用 `Range` 续传，服务器返回 200 时重写、416 时重来，网络中断保留 `.part`；完成后校验大小、SHA-256、`WinVerifyTrustEx` 代码签名与叶证书 SHA-256 指纹；失败删除 `.part` 且不安装；已校验最终文件可复用。
- `b276cc9`　**界面与安装交接**：[关于页](../apps/ui/src/home/about.rs)与[三语表](../crates/platform-win/src/locale/update.rs)新增软件更新区（更新源、保存并检查、版本状态/说明、下载校验、安装）；未配置更新源明确提示不联网及发布源/签名证书未落实。宿主经私有管道收到安装请求后再次校验；录制中或迁移/备份/数据请求未完成时暂缓并提示；安全时确认后优雅退出、释放单实例锁并以普通 `ShellExecuteW("open")` 启动安装程序（保留手动选目录，不强制重启），失败提示手动运行。
- `b276cc9`　**许可核对**：新增 `geo-types 0.7.19` Apache-2.0/MIT（锁定提交 `981be9f`）与 `seahash 4.1.0` MIT（锁定提交 `94b632a` 的后继补许可提交 `3088c5c9`）独立许可文件并写入 `tools/setup/licenses/sources.json` 校验值；`collect-notices.ps1` 输出 **284 个 crate、211 份文本、0 项缺失**（此前 210 份文本且两包缺失）。
- `b276cc9`　**离线单测**：清单字段/HTTPS/哈希/指纹/大小与未知字段拒绝、版本比较、更新源 URL 规则、安装包路径与 `.part` 命名、未签名文件签名拒绝（4 项）。

**有限检查**　`cargo check -p platform-win --offline`、`cargo check -p highlighter-host --lib --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有 30 条未使用代码警告）；`cargo test -p highlighter-host --lib update:: --offline`：**4 passed / 0 failed**；`cargo test -p highlighter-host --lib settings::data --offline`：**4 passed / 0 failed**；`collect-notices.ps1 -OutputDirectory .tmp-p23/notices` 输出 284 crates / 211 texts 且无缺失告警。未运行 UI 单测、真实网络检查/下载/续传、签名安装包或安装程序。

**未完成 / 待确认**　发布源与签名证书/私钥未落实，当前未签名构建无法通过证书指纹校验；真实签名包的 Authenticode 校验与指纹提取、HTTPS 检查/重定向拒绝、200/206/416 续传与中断重试、校验失败不安装、录制或迁移/备份期间暂缓安装、退出宿主后启动安装程序与手动选目录、关于页三语布局均待实机确认。`seahash` 许可文本取自锁定提交下一提交，`sources.json` 按锁定提交匹配；未重新打包验证声明文件。**P0–P2 清单项已完成；下一项回补 P1-4 未完成缺口（标注、鼠标效果、空闲片段建议、分轨音频编辑）。**

## 2026-12-18 · P2-2 多语言收尾（源码，未入包）

按开发清单从 P2-2 收敛三语界面与底层提示，版本号仍为 0.9.3。**未启动应用、未实机切换语言或操作页面，未打包或推送；未运行 UI/全仓测试、CI、自动化，只做离线编译。**

- `30abf27`　[语言表](../crates/platform-win/src/locale.rs)与分表：补全宿主 AI 验证、HTTP/网络、OCR 翻译、流式生成、设置存储、用量扫描/价格、截图历史/目录/修订、拆图与图像处理、剪贴板收录/解释、外观/输出/水印/遮罩/偏好、录制项目等 170 条底层错误/状态提示，并补「路径」「搜索本地文件」「可选」及录屏工作台当前说明文案；新增 `tr_error` 处理带 HTTP 状态码、错误码、Codex 会话路径与自定义功能名的格式化错误。
- `30abf27`　界面路径：录屏工作台、本地搜索设置与用量页状态消息改存稳定键并在渲染时翻译；修复用量自定义区间/导入/加载/清除错误在简体模式显示 `config.usage.*` 原始键的问题，来源 `last_error` 走 `tr_error`；答案状态、模型/向导/编辑器、提示词加载/保存、文档识别、剪贴板识字、截图历史、代理与拆图错误统一经 `tr_error` 显示；原版 ZIP 预览摘要改用三语格式并按语言连接名单；自定义功能默认名称与提示词按当前语言生成。
- `30abf27`　语言切换刷新：[窗口帧](../apps/ui/src/window_frame.rs)与[宿主](../apps/host/src/lib.rs)收到 `locale::CHANGED` 后无条件重载语言并刷新——窗口更新子窗标题、调用 `refresh_windows` 强制重渲染子视图/已打开筛选菜单/输入框占位符并通知重绘；宿主同步刷新托盘提示、画布、长截图、水印与贴图角标。本地搜索默认分类名仅在未编辑时随语言更新，保留已编辑输入、OCR 语言与翻译方向。

**有限检查**　`cargo check -p platform-win --offline`、`cargo check -p highlighter-host --lib --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有 30 条未使用代码警告）。未运行 UI 单测、全仓测试、语言切换实机操作或应用启动。

**未完成 / 待确认**　简中/英文/繁体逐页一致性与切换保留输入、OCR 语言、翻译方向，已打开筛选菜单/输入框占位符/子窗标题刷新，宿主底层提示与格式化错误在英文/繁体下的显示，原版 ZIP 预览摘要、长录屏说明与自定义功能默认值三语效果均待实机确认；诊断包 README、录屏文件名模板与工程编辑记录备注属于存储数据，仍保留中文。**下一项 P2-3 更新渠道、签名与许可。**

## 2026-12-18 · P2-1 原版数据迁移与备份兼容（源码，未入包）

按开发清单从 P2-1 继续补齐数据设置来源区分与原版 ZIP 只读导入，版本号仍为 0.9.3。**仅用合成 ZIP 做离线编译与宿主定向单测，未读取真实原版备份/目录，未运行 UI/全仓测试、CI、自动化，未启动应用，未打包或推送。**

- `0bd13b4`　[原版备份模块](../apps/host/src/settings/data/backup/legacy.rs)：`classify` 区分 Native 目录、账户绑定 `.hnbackup` 与普通原版 `.zip`；`.hnbackup` 继续由现有账户 DPAPI/密码恢复流程处理，不绕过账户绑定。只读 ZIP32 解析支持 EOCD/中央目录/本地头、存储与 Deflate、CRC、路径安全校验，限制大小/条目数并跳过加密/ZIP64/不支持压缩条目。
- `0bd13b4`　**预览与导入**：`preview` 列出支持 PNG、冲突（当前截图历史目录确定性目标名或附属文件已存在）、跳过项及原因（目录/加密/非 PNG/无效或超限 PNG/不安全路径/ZIP64/过大/读取失败）与示例名称，不写目标目录；`.hlbackup.zip` 非普通 ZIP 时给出未支持解密提示并声明原数据未改动。`import` 重新校验，解码 PNG 生成 Native 命名与缩略图，通过临时文件 + 不覆盖移动写入截图历史目录；重复导入冲突跳过，失败/取消删除本次新建文件；仅导入普通 ZIP 中 PNG 截图，其他原版数据类型列为跳过项。
- `0bd13b4`　[数据设置界面](../apps/ui/src/home/system/backups.rs)与[三语文案](../crates/platform-win/src/locale/backups.rs)：文件选择器与提示区分 `.hnbackup` 与原版 ZIP；原版预览卡片展示计数、字节、示例、跳过原因，确认导入说明只读/回滚，取消与关闭保护沿用；补充原版 ZIP 预览/导入/错误与跳过原因翻译。
- `0bd13b4`　**定向单测**：来源分类；合成 ZIP（存储/Deflate PNG、非 PNG、目录、越界路径、加密条目、损坏 PNG）预览计数与原因；导入生成合法 Native 文件名与缩略图、重复冲突、取消回滚；非 ZIP 与 `.hlbackup.zip` 拒绝。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有 30 条未使用代码警告）；`cargo test -p highlighter-host --lib settings::data::backup --offline`：**4 passed / 0 failed**。未运行 UI 单测、真实原版备份导入或应用启动。

**未完成 / 待确认**　原版真实 ZIP/加密 `.hlbackup.zip` 格式与解密、原版设置/剪贴板/用量/录屏工程迁移、原版数据目录直接迁移、ZIP 编码边界、导入截图在历史页显示与缩略图、回滚清理及三语文案均待实机或原版样本核对；当前仅支持普通 ZIP PNG 截图导入。**下一项 P2-2 多语言收尾。**

## 2026-12-18 · P1-8 用量页面与备份（源码，未入包）

按开发清单从 P1-8 继续补齐价格行内编辑与校验、来源大小/时区、键盘提示、导入边界与可选用量备份模块，版本号仍为 0.9.3。**仅做离线编译与宿主定向单测，未运行 UI/全仓测试、CI、自动化，未启动应用或实机操作用量页/备份，未打包或推送。**

- `31f7df2`　[价格行内编辑](../apps/ui/src/home/usage/view.rs)与[页面状态](../apps/ui/src/home/usage.rs)：单价表行内就地编辑与新增版本，保留草稿并按原模型+生效日期在重载时恢复编辑行；逐字段校验模型、生效日期和单价范围，重复/超过 100 条时高亮字段并提示，输入时清除错误，保存后重新查询重估；[pricing.rs](../apps/host/src/usage/pricing.rs) 新增生效日按日计价与校验拒绝单测。
- `31f7df2`　**来源与时区**：[SourceStatus](../apps/host/src/usage/types.rs) 增加发现日志总大小，[扫描](../apps/host/src/usage/scan.rs) 汇总文件字节数；[Store::data_size_bytes](../apps/host/src/usage/store.rs) 统计 Native 账本/回退副本/导入快照大小；[time::local_time_zone_label](../apps/host/src/usage/time.rs) 显示 Windows 时区名与 UTC 偏移；覆盖状态新增来源日志大小、数据库大小、时区与相对扫描时间。
- `31f7df2`　**键盘提示与导入边界**：工具栏下显示键盘操作提示，小时热力图支持焦点与方向键/Home/End 导航及提示；导入预检按 8 MiB UTF-16 上限最坏字节数（3 倍）拦截，报告解析/区间/行数/身份/重叠/上限及存储错误使用三语翻译显示；保留既有悬浮筛选、小时/天/月详情与导入不累计逻辑。
- `31f7df2`　**用量备份范围**：[backup::Module](../apps/host/src/settings/data/backup.rs) 新增可选「用量统计」模块，白名单仅包含 `usage.json`、`usage.json.bak`、`snapshots.json`（[data.rs](../apps/host/src/settings/data.rs)），不读取/复制原始 CLI 日志；目录/单文件备份、预览、未完成备份清理与 UI 勾选同步（默认勾选）；恢复按文件替换、不合并账本或快照，未选择时迁移/恢复继续保留当前用量文件；[三语文案](../crates/platform-win/src/locale/backups.rs) 与预览/恢复确认说明账本+快照范围并排除原始日志。
- `31f7df2`　**定向单测**：价格生效日重估与部分/非法/重复/超限校验；备份用量白名单允许账本/快照并拒绝原始日志与临时文件。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 既有未使用代码警告降至 30 条）；`cargo test -p highlighter-host --lib usage:: --offline`：**25 passed / 0 failed**；`cargo test -p highlighter-host --lib settings::data::backup --offline`：**1 passed / 0 failed**。未运行 UI 单测、实机价格编辑/导入导出或备份恢复。

**未完成 / 待确认**　行内编辑布局与焦点、草稿跨筛选/重载保留、字段错误与三语提示、改价重估显示、来源日志大小/数据库大小/时区名/相对时间、键盘提示与热力图导航、导入错误本地化、用量备份模块创建/预览/恢复替换及未选择时迁移保留均待实机确认；备份恢复不做账本或快照合并。**下一项 P2-1 原版数据迁移与备份兼容。**

## 2026-12-18 · P1-7 用量增量与统计口径（源码，未入包）

按开发清单从 P1-7 继续补齐用量日志增量游标与继承记录口径，版本号仍为 0.9.3。**仅用合成数据做离线编译与宿主定向单测，未读取真实 CLI 日志，未运行 UI/全仓测试、CI、自动化，未启动应用或实机用量页，未打包或推送。**

- `4096e08`　[缓存与游标](../apps/host/src/usage/store.rs)：`CachedFile` 新增 `cursor: Option<FileCursor>`，保存已消费字节偏移、前缀首/中/尾 4 KiB 指纹与来源检查点；旧缓存无游标时自动整文件解析并重建游标。
- `4096e08`　[扫描调度](../apps/host/src/usage/scan.rs)：stamp 变化且为 Codex/DSH 纯换行日志时校验旧前缀指纹，通过则仅读取 `offset` 之后的新增字节与指纹窗口并续读；截断、替换、尾未换行、压缩文件、检查点失效或超限回退整文件重建并替换贡献。`ScanReport` 新增 `incremental` 与 `bytes_read`。重复刷新命中 stamp 缓存不重读、不重复计费。
- `4096e08`　[Codex 增量](../apps/host/src/usage/codex.rs)：纯 JSONL 检查点包含桶扫描状态（模型/服务档位、累计差值基线、压缩记录、去重、fork 重放）与明细完整累加器（上下文、累计 token、fork 截止、会话/项目/模型桶与事件时间、工具/技能调用、去重、行号），追加续读结果与整文件一致；压缩日志仍整文件重建。
- `4096e08`　[DSH 增量与继承口径](../apps/host/src/usage/dsh.rs)：纯 JSONL 保存上下文、请求模型、继承计数、`waiting_for_seed`、行号、最大 `seq` 与 Builder 累加器；追加时跳过 `seq <= 上次最大 seq` 的重复/回放行并保持 seed 等待状态；zstd 多帧仍整文件解码。DSH seed 区段、`data.inherited=true` 及低 `seq` 记录在总账与明细统一排除，总账=明细=seed 后新增用量，父会话日志各自计入；Codex 分叉重放前缀按原规则跳过。
- `4096e08`　**定向单测**：Codex 追加只读新增字节（`incremental=1` 且 `bytes_read` 小于全文）、活跃时间/工具调用跨追加、重复尾行不重计、截断重建、更大替换重建；DSH 追加增量与重复 seq 跳过、60 s 活跃时间跨追加、截断重建；DSH seed 等待跨追加与继承记录排除后总账/明细均为 25 Token 且仅保留 seed 后工具。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有 32 条未使用代码警告）；`cargo test -p highlighter-host --lib usage:: --offline`：**23 passed / 0 failed**。未运行 UI 单测、真实日志扫描、应用启动或打包。

**未完成 / 待确认**　真实 Codex/DSH 日志追加、前缀指纹误判边界、压缩日志回退、超大日志检查点体积与 64 MiB 存储上限、跨追加累计差值/活跃时间/去重及真实 seed 继承表现均待实机确认；OpenCode SQLite 仍按 stamp 整库读取。**下一项 P1-8 用量页面与备份。**

## 2026-12-18 · P1-6 文档公式与长截图编辑（源码，未入包）

按开发清单从 P1-6 继续补齐文档公式判定、源码复制、多图定位一致性并开放长截图历史编辑，版本号仍为 0.9.3。**仅做离线编译与宿主定向单测，未运行 UI/全仓测试、CI、自动化，未启动应用或实机编辑/导出，未打包或推送。**

- `3220837`　[文档 Markdown 公式判定](../apps/host/src/ai/vision/layout/markdown.rs)：单美元包裹的纯金额/数字不再被误判为公式（如 `$12$`、`$3.14$`、`$12$ 和 $34$`、`$50%$`、`$1,234.56$`）；短数字/字母分支要求 1–2 个字母，因此 `$x$`、`$x_1 + \frac{1}{2}$` 等变量与表达式仍识别为公式；行内代码与围栏代码样例保持原文，混合段落中的行内公式可拆分显示。新增定向单测覆盖金额/百分比/货币、代码样例、混合段落与复杂公式。
- `3220837`　[公式界面](../apps/ui/src/document/formula.rs)与[三语文案](../crates/platform-win/src/locale/panels.rs)：操作区新增「复制源码」，始终复制编辑框完整原文（保留 `$…$`/`$$…$$` 定界符），成功提示「已复制公式源码」；语法错误、不支持命令或超限导致无法预览时仍可复制完整源码。保留「复制 LaTeX」「复制线性文本」及线性转换失败回退。
- `3220837`　[文档定位](../apps/ui/src/document/local.rs)与[多图来源](../apps/ui/src/document/sources.rs)：本机识字行框映射写入 `Mapping` 前裁剪到已确认选区，保证点选/高亮与结果块范围一致；确认后源图清理改按数组真实索引重映射（保留原 `number` 显示编号），文本编辑后仍停止套用旧行位置。
- `3220837`　[历史编辑](../apps/host/src/surface/gallery/revision.rs)与[截图历史页](../apps/ui/src/home/shots/view.rs)：取消 `Source::Long` 的编辑限制，长截图卡片显示「编辑」，可从历史打开编辑器、保存新修订并重开；保留原图 V1、20 版依赖保留规则及独立副本（含超 8M 像素大图另存合成副本）行为；同步更新[使用说明](../docs/tools-guide.txt)。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有 32 条未使用代码警告）；`cargo test -p highlighter-host --lib ai::vision::layout::markdown --offline`：**2 passed / 0 failed**。未运行 UI 单测（既有历史 `Stop` 枚举编译阻塞）、实机长截图编辑/重开/副本保存或应用启动。

**未完成 / 待确认**　金额与代码判定、混合段落行内公式、复杂公式显示、预览失败复制源码、多图来源编号与行定位、长截图历史编辑/修订重开/独立副本及大图限制均待实机确认；本地公式渲染仍未覆盖完整 TeX，超出范围时保留源码可复制；多图行定位仍依赖识别后端返回的行框。**下一项 P1-7 用量增量与统计口径。**

## 2026-12-18 · P1-5 OCR、长图和表格（源码，未入包）

按开发清单从 P1-5 继续补齐本机识别的多栏/竖排阅读顺序、长图接缝去重与表格合并单元格导出，版本号仍为 0.9.3。**仅做离线编译与定向单测，未运行 UI/全仓测试、CI、自动化，未启动应用或实机识别/导出，未打包或推送。**

- `299e9cb`　[阅读顺序与去重](../apps/host/src/local_ocr/order.rs)：识别完成后仅对行输出执行归一化：按矩形重叠/包含关系去除长图重叠区重复行（保留较长文本）；统计高窄行占比识别竖排，按列从右到左、列内自上而下排序；横排按整页宽 60% 识别通栏行作为分隔带，区段内按水平重叠聚类为多栏（仅当栏间垂直范围确实重叠时按栏目从左到右、栏内自上而下排序），单栏退回自上而下；无坐标行保持在末尾。所有行保留原图 `bounds`，[Image::read](../apps/host/src/local_ocr.rs) 在 Paddle/Windows OCR 回退选择后统一后处理，不改变引擎与取消/限额逻辑。
- `299e9cb`　[表格还原与 XLSX](../apps/host/src/table.rs)：行聚类先按常规高度文字定位基准行，高单元格按最大纵向重叠并入对应行并计算 `row_span`；列切分仍按重复空白间隙计算，单元格按水平边界跨过列切分时记录 `col_span`；被合并范围覆盖的重复单元格剔除，合并列表排序后写入 [xlsx](../apps/host/src/table/xlsx.rs) 的 `<mergeCells><mergeCell ref="A1:B1"/></mergeCells>`，普通表格行为保持不变。
- `299e9cb`　**定向单测**：新增双栏+通栏标题顺序、竖排右起顺序、重复行去重、普通 2×2 表格、跨两列表头与跨两行单元格合并及 XLSX `mergeCells` 断言。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用代码警告）；`cargo test -p highlighter-host --lib local_ocr:: --offline`：**2 passed / 0 failed**；`cargo test -p highlighter-host --lib table:: --offline`：**1 passed / 0 failed**。未运行 UI 单测、实机 PaddleOCR/Windows OCR 或 Excel 打开验证。

**未完成 / 待确认**　多栏/竖排排序规则为基于几何框的启发式，真实双栏排版、竖排中日文、通栏图注与复杂混排效果待实机确认；长图接缝去重依赖框重叠与文本包含，可能对极近重复行误合并；表格跨行/跨列合并依赖 OCR 框尺寸与列切分，复杂合并表头/斜线表/XLSX 打开效果待确认；Windows OCR 回退保留。**下一项 P1-6 文档公式与长截图编辑。**

## 2026-12-18 · P1-4 时间线、剪辑与导出（源码，未入包；部分完成）

按开发清单从 P1-4 继续，先接通基于 P1-3 播放器的片段裁剪、静音/音量调整、编辑记录持久化与 MP4/WebM/GIF 导出，版本号仍为 0.9.3。**仅做离线编译与宿主定向单测，未运行 UI/全仓测试、CI、自动化，未启动应用或实机录制/导出，未打包或推送。**

- `273e791`　[编辑记录与导出](../apps/host/src/recording/projects.rs)：`ProjectEdit` 增加 `data`（旧记录兼容）；新增 `EditData { trim_start_ms, trim_end_ms, mute, volume_percent }`、`latest_edit_plan` 与 `save_project_edit_plan`，编辑计划以 `trim-audio` 记录独立保存在项目索引中，不修改原片。新增 `export_project`：校验路径/裁剪范围/格式，按格式用 FFmpeg `-encoders` 核对 `libx264+aac`（MP4）、`libvpx+libvorbis`（WebM）、`gif`（GIF），缺失时返回具体错误；使用 `-ss/-t` 与 `volume` 滤镜/`-an` 输出到原片旁不重名的 `原名-export.mp4/.webm/.gif`（绝不覆盖原片）；读取 `-progress pipe:1` 更新进度（千分比），取消时终止 FFmpeg 并删除半成品，失败/空文件清理并返回错误；新增编码器列表解析测试。
- `273e791`　[录屏工作台](../apps/ui/src/home/recording.rs)与[主窗键盘](../apps/ui/src/home/recorder.rs)：播放器新增裁剪范围显示与进度条高亮、设起点/终点为当前位置、预览裁剪（从裁剪起点播放并在终点停止）、静音切换、音量 50/100/150/200% 循环、MP4/WebM/GIF 格式循环、保存编辑记录（重开项目自动恢复最近计划）、导出/取消导出、导出进度与结果提示；播放器快捷键仅响应空格播放/暂停、左右方向键 ±5 秒、Esc 关闭播放器并显示对应提示，不采集输入内容；补充[三语文案](../crates/platform-win/src/locale/recording.rs)与 Ctrl+K「剪辑与导出」搜索定位。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用代码警告）；`cargo test -p highlighter-host --lib recording:: --offline`：**7 passed / 0 failed**（新增导出编码器解析断言）。未运行 UI 单测、实机 FFmpeg 导出、真实项目保存/重开或应用启动。

**未完成 / 待确认**　编辑记录保存与重开、预览裁剪与导出时间一致性、MP4/WebM/GIF 实际编码与编码器缺失提示、进度/取消/失败清理、不覆盖原片及快捷键行为均待实机确认。**本项部分完成**：片段裁剪、静音、混合音轨整体音量调整与导出已接入；标注、鼠标效果、空闲片段建议及分轨音频编辑（当前文件为已混合单音轨）尚未接入。**下一项 P1-5 OCR、长图和表格。**

## 2026-12-18 · P1-3 录制项目历史与回放（源码，未入包）

按开发清单从 P1-3 继续补齐录制项目索引、素材管理、缩略图与内置播放器，版本号仍为 0.9.3。**仅做离线编译与宿主定向单测，未运行 UI/全仓测试、CI、自动化，未启动应用或实机录制/播放，未打包或推送。**

- `401958f`　[项目索引](../apps/host/src/recording/projects.rs)：在软件数据目录保存 `recording-projects.json`（命名互斥锁跨进程保护、原子替换写入、4 MiB 上限、最多 1000 项）。项目含稳定 `id`、名称、当前媒体路径、`source_path` 原素材关联、创建/修改时间、时长、音轨（`system`/`microphone`/`audio`）、状态（`saved`/`interrupted`/`recovered`/`legacy`）、`edits` 编辑记录与 `removed` 标记；`append_project_edit` 供后续剪辑记录。录制成功/中断时登记项目（含音轨掩码），失败保留会话时登记 `interrupted` 项目并在恢复后更新为 `recovered`（记录恢复编辑项）；旧输出目录 WebM 自动以稳定路径散列 ID 登记为 `legacy`，并用 FFmpeg 探测时长/音轨。提供 `list_projects`（实时标记文件缺失）、`remove_project`（仅移除记录保留文件）、`restore_project`、`delete_project_media`（删除当前媒体并标记移除）、`locate_project`（资源管理器定位，缺失报错）。
- `401958f`　**缩略图与播放器**：`video_thumbnail` 用 FFmpeg 单帧定位输出 PNG；`start_player` 启动 `fps=12, scale<=800` 的 FFmpeg PNG 图像流会话，后台线程按 PNG 块读取最新帧，`PlayerSession::take_latest/finished/stop` 管理生命周期。UI 每次定位都会销毁旧会话并只读取新会话，快速拖动时旧帧无法回传；`media_duration_ms` 为缺少元数据的旧项目补测时长。
- `401958f`　[录屏工作台](../apps/ui/src/home/recording.rs)：新增「录制项目」列表（异步加载与按需缩略图、状态/时长/音轨/编辑记录数/缺失与移除标记、原素材路径、播放/定位/移除记录/恢复记录/删除素材（二次确认）），保留最近录制与默认播放器入口；新增内置播放器区域（画面、播放/暂停、前进/后退 5 秒、可点击并拖动定位的进度条、时间显示、关闭），离开页面或开始录制时停止播放。补充[三语文案](../crates/platform-win/src/locale/recording.rs)、Ctrl+K「录制项目/内置播放器」定位与搜索关键词。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用代码警告）；`cargo test -p highlighter-host --lib recording:: --offline`：**7 passed / 0 failed**（新增 FFmpeg 信息解析、项目 ID/音轨断言）。未运行 UI 单测、实机录制/回放、真实 WebM 探测/缩略图/定位或应用启动。

**未完成 / 待确认**　项目记录保存与跨进程锁、旧 WebM 自动登记与时长/音轨探测、失败/恢复项目关联、移除记录/删除素材/文件缺失提示、缩略图生成、内置播放器播放/暂停/拖动定位与快速定位不显示旧帧、离开页面停止播放均待实机确认；时间线剪辑与导出仍属 P1-4，当前编辑记录仅数据模型与显示。**下一项 P1-4 时间线、剪辑与导出。**

## 2026-12-18 · P1-2 内置 Everything（源码接入；资源未确认，保持外接模式）

按开发清单从 P1-2 继续接通内置 Everything 按需启动与外接模式提示，版本号仍为 0.9.3。**未提供 Everything 二进制与再分发许可材料，未启动应用或真实 Everything，未运行 UI/全仓测试/CI，未打包或推送。**

- `55848e8`　[查询宿主](../apps/host/src/local_search.rs)：新增随包资源发现（程序目录或 `tools` 下的 `Everything.exe`/`everything.exe`，且同目录存在非空 `Everything-LICENSE.txt` 才视为可用）；`Status.bundled_available` 改为按资源真实状态返回。宿主在打开搜索面板时执行 `start_bundled_if_allowed`：仅当没有任何 Everything IPC 窗口、设置 `use_bundled_everything` 开启且资源+许可齐备时，以 `-instance HighlighterNative -minimized` 启动自有实例；启动前记录已尝试，启动失败或之后通信失败不再重复启动；已有实例（含尚未应答/正在加载索引的窗口）始终优先且不会被启动或关闭。新增 `shutdown()`，仅在宿主退出时结束且等待本进程启动的自管事例子进程，用户自行启动的实例不受影响；[宿主退出流程](../apps/host/src/lib.rs)调用该函数。
- `55848e8`　[本地搜索设置页](../apps/ui/src/home/local_search.rs)与[搜索面板](../apps/ui/src/local_search.rs)：设置页按 `bundled_available` 显示随包可用说明或明确的外接模式说明，缺资源或许可文件时开关禁用；未运行/等待状态文案区分随包组件可用与外接模式；面板在随包可用且开关开启时于打开后短暂轮询等待内置实例出现（最多 8 秒，实例出现后沿用 30 秒就绪等待），补充[三语文案](../crates/platform-win/src/locale/search.rs)。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用代码警告）；`cargo test -p highlighter-host --lib local_search:: --offline`：**5 passed / 0 failed**（含随包候选路径断言）；`cargo test -p highlighter-host --lib settings::search:: --offline`：**1 passed / 0 failed**。未运行 UI 单测（既有 `Stop` 枚举阻塞）、实机 Everything 查询或随包实例启动。

**未完成 / 待确认**　**分发材料未确认**：Everything 的再分发许可/许可文本、选定版本与来源、SHA-256/资源清单及打包脚本/安装目录许可文件均未落实；因此当前没有随包组件，`bundled_available=false`，设置页与面板明确为外接模式。未实机验证外接实例优先、内置实例按需启动/加载等待、通信失败不重启、退出只关闭自管实例及设置开关启用后的实际行为。**下一项 P1-3 录制项目历史与回放。**

## 2026-12-18 · P1-1 本地搜索体验（源码，未入包）

按开发清单从 P1-1 继续补齐独立搜索面板与查询宿主的图标、文件拖出、资源管理器操作、Markdown/代码预览与 AVIF 解码，版本号仍为 0.9.3。**仅做离线编译检查与宿主定向单测，未运行 UI/全仓测试、CI、自动化，未启动应用或访问真实 Everything/用户文件，未打包或推送。**

- `7882e0c`　[查询宿主](../apps/host/src/local_search.rs)：新增 `shell_icon`，用 `SHGetFileInfoW` 取逐文件/文件夹 Shell 图标，经 `GetIconInfo`/`GetDIBits`（含 1bpp 掩码回退）转 PNG 并按文件夹/扩展名（自定义图标类型按完整路径）缓存 256 项。AVIF 预览经 Windows Imaging Component（`IWICImagingFactory`/`IWICFormatConverter`）解码转 PNG（像素上限 16,777,216），失败时返回 `image-decode-failed` 元数据；`Preview` 新增 `image_png` 标记。文本/图片 512 KiB / 24 MiB 等原有限制保持不变。
- `7882e0c`　[独立搜索面板](../apps/ui/src/local_search.rs)与[原生拖放](../apps/ui/src/file_drag.rs)：可见行按需异步加载图标（按 key 缓存，失败回退扩展名徽标/文件夹图标）；行按下后移动 4px 且目标为文件时经 `DoDragDrop`+`IDataObject`/`IDropSource` 提供 `CF_HDROP` 任意文件拖出，目录不启动拖动，拖动后抑制误触单击；新增「复制文件」按钮（`CF_HDROP` 写入剪贴板，可粘贴到资源管理器），复制路径/文件给予底部提示。保留既有打开所在目录、打开、双击/Enter/Ctrl+Enter 与分页追加不改变选择的行为。
- `7882e0c`　**只读预览**：Markdown 按标题/段落/列表/引用/分隔线/代码块解析为原生文本元素，不解析或执行 HTML；代码按行号显示（单文件最多 4000 行，代码块最多 400 行，Markdown 最多 2000 块，超出提示）；AVIF 转码图按 PNG 显示；补充 `image-decode-failed` 与新界面[三语文案](../crates/platform-win/src/locale/search.rs)，以及复制/拖放错误的本地化文案。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用代码警告）。`cargo test -p highlighter-host --lib local_search:: --offline`：**5 passed / 0 failed**；`cargo test -p highlighter-host --lib settings::search:: --offline`：**1 passed / 0 failed**。未运行 UI 单测（既有 UI 测试编译受历史 `Stop` 枚举引用阻塞）、实机 Everything 查询、真实文件拖放/剪贴板/AVIF 解码或应用启动。

**未完成 / 待确认**　真实 Shell 图标加载与缓存、文件拖入其他应用、目录不可拖出、复制文件后粘贴到资源管理器、Markdown/代码预览排版与三语、WIC 解码 AVIF（依赖系统 AVIF 图像扩展，缺失时显示元数据）、图标/拖拽与键盘焦点交互、滚动追加选择保持和面板布局/DPI 均待实机确认。内置 Everything（P1-2）仍需单独核对资源与许可。**下一项 P1-2 内置 Everything。**

## 2026-12-18 · P0-5 FFmpeg 随包分发准备（源码与脚本，未随包）

在 P0-4 之后按开发清单补齐 FFmpeg 能力校验与可选随包脚本入口，版本号仍为 0.9.3。**未复制或提交任何 FFmpeg 二进制，未运行安装脚本或打包，未启动应用、实机录制或推送。**

- `33e3bef`　[录制引擎](../apps/host/src/recording.rs)：`find_ffmpeg` 改为候选探测：依次检查程序目录 `ffmpeg.exe`、`tools/ffmpeg.exe` 与 PATH 中的 `ffmpeg`，对每个候选执行 `ffmpeg -hide_banner -encoders` 并解析编码器列：必须有 `libvpx`（缺则 `ERROR_ENCODER_VPX=12`），并记录是否含 `libvorbis`；有音频请求但候选缺 Vorbis 时返回 `ERROR_ENCODER_VORBIS=13`，关闭声音仍可录无声视频。未找到可用候选沿用 `ERROR_NO_ENCODER=2`，三处提示改为具体说明（安装完整版并加入 PATH 或将 ffmpeg.exe 放入程序目录）。区域准备与中断恢复统一走该探测，补充解析器定向单测。
- `33e3bef`　[打包脚本](../tools/setup/build.ps1)、[第三方声明](../tools/setup/collect-notices.ps1)与 [NSIS](../tools/setup/HighlighterNative.nsi)：新增可选 FFmpeg 资源清单参数（默认 `tools/setup/ffmpeg-resources.json`、资源目录 `.tmp-ffmpeg-resources`）。仅当清单存在时校验 `version`/`license`/`source_url`（https）、`binary` 与 1–8 个 `notices` 的名称/大小/SHA-256，复制为安装目录 `ffmpeg.exe` 与声明文件，生成 NSIS `ffmpeg_files` 宏并传 `-DHAVE_FFMPEG=1` 与 `-DFFMPEG_INCLUDE`，清单信息追加到第三方声明；NSIS 支持可选文件的事务安装/回滚/卸载与 `FfmpegPayload` 注册表标记；`collect-notices.ps1` 新增可选 `-Ffmpeg` 参数。清单缺失时脚本保持原有载荷与行为（不随包 FFmpeg）。两个 PowerShell 脚本已用 PowerShell 解析器做语法检查。
- **本地环境核对（仅作参照，未采用）**　本机 PATH 中的 FFmpeg 为 `8.1.1-full_build-www.gyan.dev`（GPL 启用：`--enable-gpl --enable-version3`），`ffmpeg.exe` 227,398,656 字节、SHA-256 `09948d4cdd0650da6ff5a87577469f2a218dc2615ae379f8f734d24c49de0f73`，`-encoders` 含 `libvpx` 与 `libvorbis`。该目录下只有二进制、未附分发许可/源码获取材料，来源与再分发材料尚未确认，未复制到仓库或安装包。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用代码警告）；`cargo test -p highlighter-host --lib recording:: --offline`：**5 passed / 0 failed**（新增编码器列表解析与错误码断言）。PowerShell 解析器检查 `build.ps1`、`collect-notices.ps1` 语法通过。未运行安装脚本、7-Zip/NSIS、打包、应用或测试采集；未运行 PowerShell 部分逻辑的单测。

**未完成 / 待确认**　FFmpeg 随包资源未获确认：缺少选定的官方/第三方构建来源与版本信息、可核验 SHA-256、GPL/LGPL 对应的许可与源码获取/提供方式、第三方组件声明文本；仓库尚无 `tools/setup/ffmpeg-resources.json` 与 `.tmp-ffmpeg-resources` 输入。因此**当前安装包仍未内置 FFmpeg**，只完成了安装目录优先探测、PATH 兼容、能力提示与脚本可选接入；获取资源后还需按新清单验证打包与安装目录解析、PATH 回退及缺 VP8/Vorbis 提示。**下一项进入 P1（P1-1 本地搜索体验）。**

## 2026-12-18 · P0-4 异常收尾与素材恢复（源码，未入包）

在 P0-3 之后按开发清单补齐录制异常收尾、临时文件隔离与中断素材恢复，版本号仍为 0.9.3。**仅做离线编译检查与既有录制定向单测，未运行全仓测试/CI/自动化，未启动应用、实机录制或触发磁盘满/崩溃/恢复，未打包或推送。**

- `030b8bd`　[WGC 采帧](../apps/host/src/recording/wgc.rs)：`next_frame` 接受停止标志，帧等待改为 50 ms 分片检查并返回 `Interrupted`，停止时采集线程可及时退出，不再等满 2 秒帧超时。
- `030b8bd`　[录制引擎](../apps/host/src/recording.rs)：每次录制在输出目录的隐藏子目录 `.recording/<时间戳>` 中写 `video.part`、音频 WAV 与增益 `meta.txt`，成功后清理；临时文件不进 `recent_recordings`（并过滤旧 `.video.` 等名称）。编码器等待改为 5 秒超时后强制结束并回收，读取 FFmpeg stderr 尾部识别磁盘满（`ERROR_DISK=11`）。循环结束后按阶段区分主动停止/取消、窗口中断与失败；停止阶段捕获线程与编码进程均完成回收。
- `030b8bd`　**失败与中断恢复**：主动取消或 0 帧失败清理会话目录；已有帧但采集/编码失败、编码器超时退出或异常时，把会话素材保留到 `.recovery/`（原素材不覆盖），失败不更新 `RecordingLastOutput`。新增 `recovery_pending` 与 `recover()`：仅在空闲时扫描 `.recovery`/`.recording`，对每个会话用 FFmpeg 重试音频混音或重新封装为新且不重名的 `<原名>-recovered.webm`；崩溃时头长度为 0 的 WAV 在会话目录内复制修复副本再使用，不修改原文件；成功后写 `recovered.txt` 标记，原素材保留。新增宿主命令 `RECORD_RECOVER=67`。
- `030b8bd`　[录屏工作台](../apps/ui/src/home/recording.rs)与三语[文案](../crates/platform-win/src/locale/recording.rs)：空闲且存在待恢复素材时显示「中断录制恢复」区域与「恢复中断录制」按钮，恢复后刷新最近录制与待恢复数量并显示结果；新增磁盘满与恢复相关文案和 Ctrl+K 搜索定位。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用代码警告）；`cargo test -p highlighter-host --lib recording:: --offline`：**5 passed / 0 failed**（新增临时/恢复命名与磁盘错误识别断言）。未运行实机录制、FFmpeg/WGC、崩溃或恢复演练、UI/全仓测试、CI、自动化或应用启动。

**未完成 / 待确认**　首帧超时、目标丢失、磁盘满、编码器退出与宿主关闭的实机行为，停止后线程/进程回收，`.recording`/`.recovery` 素材保留、恢复新文件与原素材不覆盖、临时文件不出现在最近录制、失败不改上次成功路径均待实机确认；录制素材恢复只生成新文件，不自动删除原素材或已恢复标记。**下一项 P0-5 FFmpeg 随包分发准备。**

## 2026-12-18 · P0-3 全局快捷键与控制条（源码，未入包）

在 P0-2 之后按开发清单补齐录制全局快捷键、控制条重开与停止阶段处理，版本号仍为 0.9.3。**仅做离线编译检查与既有录制定向单测，未运行全仓测试/CI/自动化，未启动应用、实机注册热键或录屏，未打包或推送。**

- `fb8cfb7`　[命令表与热键](../apps/host/src/home.rs)、[快捷键寄存](../apps/host/src/tools/keys.rs)：`KEY_COMMANDS` 在原有 24 项后追加「开始/停止录制」（`RECORD_TOGGLE=65`）与「暂停/继续录制」（复用 `RECORD_TOGGLE_PAUSE=63`），原有命令编号不变；热键 ID 追加 86/87。默认未绑定，沿用设置页录入、右键清除、保存与冲突提示；`WM_HOTKEY` 处理增加按键仍按下校验（结合 `MOD_NOREPEAT` 防止按住连续切换），新增录制切换与暂停/继续动作。
- `fb8cfb7`　[录制引擎](../apps/host/src/recording.rs)：新增 `toggle()` 按状态机启动/停止/取消，`PHASE_STOPPING` 忽略重复触发；新增 `show_bar()` 与内存中的控制条区域记录（区域录制保留选区位置），允许活动会话重开已被关闭的控制条。停止期间保持不可重复启动，准备阶段仍可取消。
- `fb8cfb7`　[托盘](../apps/host/src/lib.rs)、[录屏工作台](../apps/ui/src/home/recording.rs)与[控制条](../apps/ui/src/recording_bar.rs)：托盘菜单按阶段显示「取消录制 / 停止录屏 / 正在停止录制…」并禁用停止中操作，活动会话增加「显示录屏控制条」；工作台状态行新增「显示控制条」按钮，准备阶段按钮改为「取消录制」；控制条准备阶段同样显示「取消录制」。快捷功能「其它」页与快捷键列表加入两项录制命令并补充[三语文案](../crates/platform-win/src/locale/recording.rs)，修正快捷命令返回状态包时不覆盖主窗状态位。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用代码警告）；`cargo test -p highlighter-host --lib recording:: --offline`：**4 passed / 0 failed**。未运行实机热键、UI/全仓测试、CI、探针、自动化或应用启动。

**未完成 / 待确认**　全局快捷键实际注册、改键/清除/冲突提示、按住不重复切换、游戏模式暂停、托盘/工作台/控制条状态同步、控制条意外关闭后重开、准备中取消与停止中禁止重启均待实机确认。录制仍无录制项目/剪辑导出；**下一项 P0-4 异常收尾与素材恢复。**

## 2026-12-18 · P0-2 麦克风与混音（源码，未入包）

在 P0-1 之后按开发清单接入录制音频双路采集与混音，版本号仍为 0.9.3。**仅做离线编译检查与针对本次改动的离线单元测试，未运行全仓测试/CI/自动化，未启动应用、实机录制或访问麦克风，未打包或推送。**

- `e226d23`　[音频采集](../apps/host/src/recording/audio.rs)：`capture` 支持默认渲染端点回环（系统声音）与默认输入端点（麦克风），沿用共享模式原生混音格式；失败返回原因交录制引擎处理。`mux` 将保留音轨经 FFmpeg `filter_complex` 重采样到 48 kHz 立体声、按各轨增益 `volume`、`amix` 混合并用 `alimiter` 限幅后编码 libvorbis，视频流直接复制。双路各自写临时 WAV，停止后清理。
- `e226d23`　[录制引擎](../apps/host/src/recording.rs)：新增 `ActiveClock` 供视频循环与所有音轨共用，暂停/恢复时统一扣除暂停时间，音轨按同一活动时钟补齐静音。按设置支持无声、仅系统声、仅麦克风与混音；按轨收集采集结果，混合失败时逐轨回退，全部失败时保留无声视频；状态新增 `audio_tracks`/`audio_warning`/`audio_known` 并打包上送，反映实际保留音轨与权限拒绝/设备断开/混音失败/合并失败提示。
- `e226d23`　[录制设置](../apps/host/src/settings/recording.rs)与[工作台](../apps/ui/src/home/recording.rs)：`RecordingSettingsV1` 新增 `audio_microphone`（默认 false，旧设置兼容）、`audio_system_gain`/`audio_microphone_gain`（50/75/100/125/150/200%，默认 100）；工作台新增麦克风开关、双路音量选择，状态区显示实际保留音轨及警告，更新说明、[三语文案](../crates/platform-win/src/locale/recording.rs)、Ctrl+K 定位与搜索条目；控制条适配新状态解包。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用代码警告）。`cargo test -p highlighter-host --lib recording:: --offline`：**4 passed / 0 failed**（含状态打包往返、音轨/警告键、混音滤镜、录制设置）；`cargo test -p highlighter-host --lib settings::recording:: --offline`：**1 passed / 0 failed**。未运行 FFmpeg/WASAPI 实机采集、UI/全仓测试、CI、探针、自动化，未启动或安装应用。

**未完成 / 待确认**　实际麦克风采集与权限、系统声音/麦克风混合及重采样/限幅效果、麦克风默认关闭且开启后仅在录制时采集、双路与视频同步扣除暂停、权限拒绝/设备断开/混音失败时的回退音轨提示、无声/仅系统声/仅麦克风/混音四种模式、最终 WebM 音轨可播放性均待实机确认。默认输入/输出设备不做设备选择与持久化；录制项目、剪辑导出与音轨编辑仍未接入。**下一项 P0-3 全局快捷键与控制条。**

## 2026-12-18 · P0-1 窗口录制（源码，未入包）

按用户要求先同步 `origin/main`（`183a2c6`，本地保留 `f00bb85` 的交付记录提交）并确认区域录制完成后，按开发清单从 P0-1 继续。**只做离线编译检查，未运行单测/测试/CI/自动化，未启动应用、未实机录制、未打包或推送。**

- `591fdc5`　[宿主录制引擎](../apps/host/src/recording.rs)、[WGC 采集](../apps/host/src/recording/wgc.rs)与[宿主命令](../apps/host/src/home.rs)：新增 `WindowInfo`/`WindowTarget` 与 `windows()`，按 Z 序枚举可见、有标题、未最小化的顶层窗口（最多 48 个，跳过本进程、工具窗、 cloaked 与已设显示亲和性的窗口）；`start_window` 在宿主校验进程、窗口类、可见性、最小化、捕获排除与窗口矩形，`RECORD_START_WINDOW` 将 HWND 编入命令高位（低 8 位 64，位于其他高位命令匹配之前）。WGC 经 `CreateForWindow` 采集同一 HWND；窗口移动由 WGC 跟随，不重选桌面或其他窗口。倒计时后及首帧前复核目标；录制循环检测关闭/隐藏、最小化（自动暂停并显示原因，还原后点击继续）、尺寸变化（含 WGC `ContentSize` 变化）与捕获受限：关闭或尺寸变化时收尾并保存已录视频，再以 `PHASE_ERROR` 显示具体错误码。未知捕获失败仍按原逻辑处理。新增 `ERROR_WINDOW_CLOSED`/`MINIMIZED`/`RESIZED`/`BLOCKED`；`SavedWithError` 结果会更新最近输出但保留错误提示。
- `93d77d4`　[录屏工作台](../apps/ui/src/home/recording.rs)：新增「录制显示器 / 录制窗口」切换、窗口列表与重新读取按钮、选中态与刷新时的失效选择清理；开始按钮按当前目标模式分派。窗口最小化暂停显示专用提示，结束但仍保存时刷新最近录制。新增简中/繁中/英文文案，[Ctrl+K 搜索项](../apps/ui/src/home.rs)改为「录制目标」「录制窗口」并可定位到新分区。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用代码警告）。未运行 `cargo test`、全仓测试、CI、探针、自动化或实机采集。

**未完成 / 待确认**　窗口录制的实际 WGC 窗口采集、移动跟随、最小化自动暂停与还原继续、关闭/隐藏/尺寸变化时保存并提示、捕获受限提示、控制条排除、暂停/继续/停止、窗口枚举与 DPI/多屏、最终 WebM 可播放性和全屏/区域入口回归均待实机确认。窗口列表不持久化选择，只列可见且有标题的顶层窗口（最多 48 个）。录制项目、历史回放与剪辑导出仍未接入；后续已按清单接入 P0-2 麦克风与混音（见上）。

## 2026-12-18 · 在 183a2c6 上重新构建 0.9.3 Setup

按用户「构建setup安装包」在已同步的 `183a2c6` 上集中离线 Release 编译四个入口并制包，版本号仍为 0.9.3；未运行测试/CI，未启动应用或安装程序，未推送。

- [0.9.3 安装包](../dist/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · `2026-12-18 08:55` · **32,134,143 字节** · 未签名。SHA-256 `bdc03fedce894feda612c7640bd1c321e0fcb5993b850cc315039810847d5208`，与同名校验文件一致；ProductVersion 0.9.3 / FileVersion 0.9.3.0。
- 离线 Release 编译 `highlighter-native`、`highlighter-host`、`selection-toolbar`（`paste-lab`）与独立工作区 `highlighter-ocr`。`tools/setup/build.ps1 -VerifyPayload` 用 7-Zip 解包并核对 **14 项载荷哈希** 通过；第三方声明 **284 个 crate、210 份文本**，geo-types v0.7.19 与 seahash v4.1.0 仍缺独立许可文件。
- 程序源码未变（`186f027` 之后只有文档提交），新包含当前 `183a2c6` 的交接与开发清单。**制包前本机 `dist/` 中实际存在的 0.9.3 包是 19:00 的 `218b0c1` 版本**（31,772,243 字节、摘要 `d7a1ab5d…`），已原样移存 `dist/history/0.9.3-218b0c1/`；交接文档记载的 20:01 `51dd551` 与 23:38 包在本机未找到，未补造记录。
- **待确认**：新包未安装、未实机验证；区域录制、本地搜索、录屏与其他页面的实机行为仍待用户确认。

## 2026-12-17 23:43–23:58 · 区域录制首轮实机验证

用户安装 23:38 重制的 0.9.3 Setup 并授权用主屏/副屏实际验证。实际使用安装后的 highlighter-host（pid 33212）与 highlighter-native 主窗，未改代码、未重装。

- 主窗快捷功能触发截图；在主屏（3840×2160、150%）框选 900×540 后，点工具栏新摄像机「区域录制」。无标注确认，截图窗隐藏并进入录制。默认 24fps、3 秒倒计时、系统声音；输出目录出现临时 video.webm/audio.wav。
- 录制约 100 秒时读控制条通道状态：phase=3、elapsed=100。暂停 → phase=6、elapsed=100；再等 2.5 秒仍为 100；继续 → phase=3，1 秒后 elapsed=101；停止后很快得到最终 `录屏-20261217-235359.webm`（2,268,737 字节），临时文件已清理。录屏工作台显示「未录制」，最近保存为该路径。
- ffprobe：VP8 900×540、24 fps，含 Vorbis 音轨，总时长 101.083 秒。抽取 2 秒帧：内容是选区桌面（DSH 窗口边缘），无截图遮罩、工具栏或控制条。控制条窗口实际存在且 WDA_EXCLUDEFROMCAPTURE 生效（GDI 截屏不含它），位于选区下方。
- 说明：CUA 的 listApps/getWindows 不枚举 highlighter-host 的 WS_EX_TOOLWINDOW 截图窗；主窗操作仍用 CUA（快捷功能触发截图、录屏页查看、恢复/最小化），截图选区与工具栏点击改用发给该窗口的定向鼠标消息，暂停/继续/停止用控制条 BAR_MESSAGE 通道。
- 本轮未验证：带标注确认/取消、0 秒倒计时、重复启动、准备期停止与恢复、缺 FFmpeg/断屏/改分辨率、托盘菜单与工作台按钮、控制条按钮点击、负坐标副屏、全屏入口回归与打开最终文件播放。

## 2026-12-17 · 重新构建 0.9.3 Setup（含区域录制、本地搜索与录屏）

按用户「构建setup安装包」在 `a030578`（程序源码 `186f027`）上集中构建。版本号仍为 0.9.3；未运行测试/CI，未启动应用或安装程序，未推送。

- [0.9.3 安装包](../dist/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · `2026-12-17 23:38` · **32,126,303 字节** · 未签名。SHA-256 `1cd39c52a4df72f6dbcc43aab2f8b27cca468f0d9fe6ac8494751114d487c9d2`，与同名校验文件一致；ProductVersion 0.9.3。
- 离线 Release 编译四个入口：`highlighter-native`、`highlighter-host`、`selection-toolbar`（`paste-lab`）与独立工作区 `highlighter-ocr`。`tools/setup/build.ps1 -VerifyPayload` 用 7-Zip 解包并核对 **14 项载荷哈希** 通过；第三方声明 **284 个 crate、210 份文本**，geo-types v0.7.19 与 seahash v4.1.0 仍缺独立许可文件。
- 新包含[截图工具栏区域录制](region-recording-handoff.md)、本地搜索、录屏工作台/控制条/暂停/系统声音、悬浮筛选与四项反馈修复。构建前将 20:01 的 `51dd551` 包（31,846,807 字节、摘要 `a5f64d6a…`）原样移存 `dist/history/0.9.3-51dd551/`。
- **待确认**：新包尚未安装或实机验证；区域录制、本地搜索与录屏的所有实机行为待用户确认。

## 2026-12-17 · 截图工具栏区域录制（源码已接入；后纳入 23:38 的 0.9.3 包）

按[区域录制专项交接](region-recording-handoff.md)把普通桌面截图选区接到现有全屏录屏引擎，版本仍为 0.9.3。**未启动应用/WGC/WASAPI/FFmpeg，未做实机采录或 UI 验证，未构建、安装、打包或推送；20:01 的 0.9.3 安装包不含本功能，全部交互与采集结果待实机确认。**

- `b1a7f03`、`1c5aa3e`　[录屏引擎](../apps/host/src/recording.rs)与 [WGC 采集](../apps/host/src/recording/wgc.rs)：新增一次性 `RegionTarget`（来源显示器设备名、截图时 `rcMonitor`、桌面物理选区）和 `prepare_region`/`start_region`，保留全屏 `start()` 与显示器偏好。用 i64 验整块包含；先验原始选区，再保留左上角、宽高向下取偶（任一不足 2 像素提示重选）；倒计时结束及 WGC 前重查设备与边界。`CopySubresourceRegion` 的 `D3D11_BOX` 改为显示器局部源矩形，staging、输出、FFmpeg `-video_size` 和帧长统一按偶数输出尺寸并检查 `w*h*4`。首帧等待限 10 秒；WGC item 关闭不再当 `TimedOut` 忽略。首个编码帧写入后向宿主发会话通知。
- `13a8b4b`　[截图工具栏](../apps/host/src/surface/editor/toolbar.rs)新增摄像机图标「区域录制」和 `Action::RecordRegion`：白板、历史重编禁用，贴图/贴图再标注不入允许动作；有标注时确认忽略（提示马赛克和遮挡不保护视频），确认后重核窗口、选区和前台。`surface/record.rs` 先取选区快照并预检 FFmpeg/目录/设置/显示器，再隐藏截图窗并 `DwmFlush` 等桌面合成（0 秒同路）；宿主以 `REGION_EVENT` + 会话 token 核对回调，首帧写入 FFmpeg 后转交 `hidden_home` 并销毁截图窗，首帧前取消或失败恢复原窗口与标注。成功后沿用 `RecordingLastOutput` 与最近录制列表；不写 `last_display_id`、截图历史、剪贴板或自动保存，重复开始提示「已有录制正在进行」。
- `b396a7d`　[控制条](../apps/ui/src/recording_bar.rs)携带选区所在屏的物理矩形，按实际缩放/DPI 在选区下、上、右、左优先选完全在选区外且位于工作区的候选；窗口 `show:false` 创建，先设样式并检查 `WDA_EXCLUDEFROMCAPTURE` 返回值，确认安全才显示。无法避开且排除失败时保持隐藏，通过 `BAR_UNSAFE` 通知宿主在托盘提示用托盘菜单停止。全屏控制条也改为先排除后显示。
- `186f027`　三语截图/录屏文案、录屏工作台区域说明与截图历史提示；注明系统声音可能包含选区外应用的声音、可在工作台关闭，「本次不存历史」不影响区域录制。

**有限检查**　`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过；UI 仍有既有未使用代码警告（未新增测试）。未运行单测、全仓测试、CI、探针或自动化，未启动应用、未实际调用 WGC/WASAPI/FFmpeg、未安装、未打包。
**未完成 / 待确认**　窗口录制、跨屏拼接、跟随窗口、独立选区器、麦克风与混音、录制项目/回放/剪辑导出仍未接入。实机的负坐标/混合 DPI 多屏裁剪边界、首帧不含截图遮罩与控制条、倒计时中移动鼠标、带标注确认、准备阶段停止恢复、重复启动、缺少 FFmpeg、断屏/改分辨率、暂停继续计时、控制条避让/排除/隐藏提示、系统声音与无声回退、最终 WebM 可播放性和原全屏入口回归均待确认。


## 2026-12-17 · 视频录制控制条、暂停与系统声音（继续源码，未打包）

用户要求继续视频录制剩余部分。本轮在首批全屏录制源码上补齐独立控制条、暂停/继续、托盘控制、最近录制列表与默认播放设备的 WASAPI 系统声音，版本仍为 0.9.3。**未启动应用/录制设备/FFmpeg/WASAPI，未构建、安装、打包或推送；20:01 的 0.9.3 安装包仍不含录屏，全部实机效果待确认。**

- `c49d534` 新增 `--recording-bar` 独立置顶控制条（460×56、鼠标所在显示器工作区顶部、工具窗、尝试 `WDA_EXCLUDEFROMCAPTURE` 从画面排除），通过独立 `BAR_MESSAGE` 通道轮询/暂停/继续/停止并在录制结束约 1.2 秒退出；宿主增加 `PHASE_PAUSED=6`、`RECORD_TOGGLE_PAUSE=63` 与暂停期间不写帧/不计时，恢复后时间轴对齐；托盘增加暂停/继续，工作台增加暂停/继续与最近 6 个 WebM 列表（打开默认程序），Ctrl+K 可定位「最近录制」。
- `ebaa17c` 新增可选 WASAPI 回环声音：独立线程打开默认渲染端点共享回环流，写带静音补齐的临时 WAV WAVEFORMAT 原文格式；视频先写临时 video.webm，停止后用 FFmpeg `-c:v copy -c:a libvorbis` 合并，失败或无声卡则删除临时音频并回退无声成片。`RecordingSettingsV1` 增加带 serde 缺省 true 的 `audio_system`（旧保存兼容），工作台增加系统声音开关与三语文案，默认尝试录制系统声音，无麦克风/混音。
- 有限离线验证：`cargo test -p highlighter-host --lib recording:: --offline` = 2 passed（含 PHASE_PAUSED 往返）；`cargo test -p highlighter-host --lib settings::recording:: --offline` = 1 passed（含缺省 audio_system 的旧 JSON 兼容）；`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用警告）。未运行 FFmpeg/WGC/WASAPI 实机采集、UI/全仓测试、CI、探针或自动化。
- 剩余/风险：无麦克风/增益/混音、无音频逐次失败提示（静默回退无声）、无全局录制快捷键/控制条重开入口、无区域/单窗录制、无项目式历史/回放/剪辑/MP4 导出；控制条置顶与排除捕获、暂停计时与静音补齐、音画同步、FFmpeg libvorbis 可用性、WASAPI 回环（含 HDR/多声卡）与文件可播放性均待实机确认。

## 2026-12-17 · 视频录制首批源码接入（未打包）

用户随后明确「视频录制相关功能也可以开始了」，解除此前的视频录制排除。本轮按原版「录屏」工作台开始首批全屏画面录制闭环，版本仍为 0.9.3。**未启动应用/WGC 录制设备/FFmpeg，未构建、安装、打包或推送；20:01 的 0.9.3 安装包不含本功能，全部交互及采集编码效果待实机确认。当前源码含原 10 个入口 + 本地搜索 + 录屏共 12 个目标入口。**

- `35beb5f` 录制设置存储 `RecordingSettingsV1`（帧率 5/16/24/30/60 默认 24、画质 standard/high/ultra、倒计时 0/3/5 默认 3、自定义目录、上次显示器），接入备份白名单/恢复清理；最近输出单列不进备份。
- `fab836f` 宿主录制引擎：显示器枚举、对所选 HMONITOR 的 WGC 会话采帧（偶数物理像素、光标采集/去边框尝试、最近帧复写保持静止画面）、倒计时、本机 FFmpeg 路径探测、rawvideo BGRA→libvpx VP8 WebM 写入 `%USERPROFILE%\Videos\Highlighter Native\录屏\录屏-YYYYMMDD-HHMMSS.webm`；状态机与错误码、开始/停止命令、托盘开始/停止与工作台入口、宿主退出收尾和失败删除半成品。首批仅画面，无声音/暂停/控制条/区域窗口/历史/编辑。
- `a3989a2`、`e0f0e7c` 主窗页号 11「录屏」工作台（截图历史之后、划词工具之前）：显示器单选、帧率/画质/倒计时下拉、当前状态/计时/错误、开始/停止、打开保存目录、最近保存与 500ms 轮询，Ctrl+K 定位到设置分区、托盘直达；三语文案表。
- 有限离线验证：`cargo test -p highlighter-host --lib recording:: --offline` = 2 passed；`cargo test -p highlighter-host --lib settings::recording:: --offline` = 1 passed；`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用代码警告）。未运行 FFmpeg/WGC 实机采集、UI/全仓测试、CI、自动化、探针，未启动/安装/制包。
- 依赖与风险：首批依赖本机 `ffmpeg.exe`/PATH 的 FFmpeg + libvpx，未内置打包；实际 WGC 启动/权限、HDR/多屏/DPI/显卡、实时编码性能（尤其 4K/60fps）、文件可播放性、托盘/轮询与退出收尾均待实机确认。声音、控制条、暂停、区域/单窗、历史、播放与编辑导出为下一批优先项。

## 2026-12-17 · 本地搜索源码接入（未打包）

核对用户本轮新增附件后，确认均对应交接前已处理的用量筛选/趋势反馈，没有更新的实机问题。按 [DeepSeek 交接](deepseek-handoff.md#本地搜索接手记录)把「工具设置 → 本地搜索」接入源码，保留悬浮筛选、方案 A 和 Ctrl+K 设置定位；版本号仍为 0.9.3。**未启动、安装、构建、打包或推送，最新安装包仍是 20:01 的 0.9.3（10/11 入口，不含本地搜索）；当前源码已接入 11/11 入口，全部交互待实机确认。**

- `7deaa5e` 设置存储 `LocalSearchV1`：匹配路径（默认开）、结果上限 600（100–2000，失焦/Enter 保存）、八种排序、分类校验/草稿、占位内置开关，纳入备份白名单与恢复默认清理。
- `4b6021b` 宿主 Everything 只读 IPC 与文件操作：候选枚举/排序、QUERY2W 响应校验、未运行/通信异常/加载中/就绪（含空索引）、24 组查询缓存、通信失败重选一次；打开/定位/受限 Quick Look；新增 `LOCAL_SEARCH=58`、默认 Alt+F、托盘/快捷功能/宿主子进程生命周期，游戏模式门控。
- `1d2706a`、`83317ef`、`139bc71` 独立 `--local-search-ui` 面板：按鼠标所在工作区定位、840×620/最小620×420、颜色与深浅主题、三语提示、60ms 防抖、双路查询合并、旧序号丢弃、分类标签、排序、匹配路径、每页 30 条滚动/向下追加、行内定位/复制路径、Enter/双击打开、Ctrl+Enter 定位、Esc 层叠关闭、Space 预览随选择更新、失焦隐藏及 60 秒回收；修正滚动追加方向判断。
- `b9fcbdb` 主窗页号 10 设置页：状态/重新检查、打开窗口、匹配路径、结果上限、内置服务说明、分类增删/保存/恢复、Ctrl+K 定位；导航位于「划词工具」与「剪贴板历史」之间。
- 有限离线验证：`cargo test -p highlighter-host --lib local_search:: --offline` = 5 passed；`cargo test -p highlighter-host --lib settings::search:: --offline` = 1 passed；`cargo check -p highlighter-host --bins --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过（UI 仅既有未使用警告）。未跑 UI/全仓测试、CI、自动化或真实 Everything，未启动/安装/制包。
- 未完成/差异：本机未随包提供 Everything，内置启动开关只保存偏好；未做逐文件 Shell 图标、文件拖出、Markdown/代码富文本/avif 图片预览（回退元数据）。IPC 实连、面板布局焦点、前景切换、DPI/深浅色和预览需用户实机确认。

## 2026-12-17 · DeepSeek 开发交接

- [交接文档和可复制提示词](deepseek-handoff.md)以已推送的 `2da8730` 为基线。先修新增实机反馈，否则接入本地搜索。主窗仍为 10/11 个入口，最新安装包仍为 20:01 的 0.9.3。
- 用户允许接手的 DeepSeek 针对实际改动做少量离线单元测试和必要编译。本次只改文档，未测试、运行 CI、编译、启动、安装或打包。

## 2026-12-17 · 重新构建 0.9.3 Setup 并推送筛选与趋势改版（20:01）

- [0.9.3 安装包](../dist/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · 未签名。**31,846,807 字节**，SHA-256 `a5f64d6a3ecb26e7596d62d5177acc090ee6de0aa8da8bb12ec381dea8cf29ae`。
- 基于 `51dd551` 构建四个 Release 入口，纳入[方案 A、六处悬浮菜单及小时详情](handoff.md#usage-chart-update)。主窗编译产生 32 条未使用代码相关警告。打包脚本核对 14 项文件哈希，安装包摘要与校验文件一致。第三方声明收录 284 个 crate、210 份文本，geo-types 0.7.19 和 seahash 4.1.0 缺独立许可文件。
- 按用户指令推送源码与文档至 `origin/main`。安装包、模型和附件保留在本机。跳过测试和 CI，未运行或安装应用，交互效果与统计结果待实机确认。

## 2026-12-17 · 方案 A 与六处悬浮选择菜单（制包前的源码记录）

实机反馈为用量筛选过大且挤动布局、每日趋势不美观。用户选定方案 A，并明确查看小时统计即可。同步基线为 `0d1776f`，本轮保留版本 0.9.3。

- `92faf98`、`5752823`、`eea5293` 统一用量三项筛选、自动刷新和截图历史两项筛选，支持长列表查找、键盘移动和勾选。Token 改成一键开关。
- `c3c8c21` 主图改窄柱，悬浮或键盘聚焦时在独立浮层显示精确值。详情按小时、天、月切换并继承指标。日期可翻页，小时按需读取，月内跨日会话去重。
- [交接与交付范围](handoff.md#usage-chart-update)。未测试、编译、运行 CI、启动、安装或制包，未推送。未获实机确认。

## 2026-12-17 · 修复四项实机反馈后重新构建 0.9.3 Setup（19:00）

按用户「构建setup安装包」指令，在 `218b0c1`（四项实机反馈修复已提交）上再次离线 Release 编译四个入口 `highlighter-native`、`highlighter-host`、`selection-toolbar`、`highlighter-ocr`，再用 `tools/setup/build.ps1 -VerifyPayload` 制包并以 7-Zip 解包核对载荷。未改版本号。

- [0.9.3 安装包](../dist/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · **31,772,243 字节** · 未签名。摘要为 `d7a1ab5dd1a8b2611f9846fc6841166bef368d0421873c635642333f0af576be`，LastWriteTime 2026-12-17 19:00:54，ProductVersion 0.9.3；`.sha256` 与包摘要一致。
- 包内纳入用量页、更新后的使用说明和四项实机反馈修复（`6bcd6e8`、`434e7d5`、`761e426`、`78da872`）。制包脚本报告 **Verified 14 payload hashes**；第三方声明覆盖 **284 个 crate、210 份文本**；geo-types v0.7.19 和 seahash v4.1.0 仍缺独立许可文件。
- 前次 17:14 的 `34f715d` 包（31,768,543 字节、摘要 `dda1db8b220910c324a57f96a628126bf0dd74f523dbf65692f35585b37ceece`）原样移存 `dist/history/0.9.3-34f715d/`，保留安装包与 `.sha256`；更早的 41fc412 包仍在 `dist/history/0.9.3-41fc412/`。
- 未运行测试、CI、应用或安装程序，未安装、未推送；四项修复与安装体验仍待用户实机确认。

## 2026-12-17 · 0.9.3 四项实机反馈源码修复（随后已重制安装包）

用户用 17:14 重制的 0.9.3 安装包实机验证报告四项问题。按最高优先级先修源码；随后按用户指令于 19:00 重新构建 0.9.3 Setup（见上节）。未改版本号、未推送。本轮不运行单元测试、自动化、程序或安装包，只做离线编译检查。

- `6bcd6e8` OCR 原文覆盖偶发留用源图：右键附件截图可见仅 6 条浅蓝 OCR 画底，红框的多行（SHA/哈希、ProductVersion、安装包未签名）仍是源图字体/下划线。`overlay.rs::original()` 原先只用 18px 字体量，放不下就放弃；改为仅对绘制裁掉尾部空白并依次尝试 17–10px，完整放进源行矩形才重绘且用后恢复原字体，不改 OCR 结果文本。
- `434e7d5` 用量每日趋势悬浮时新增说明行导致布局跳动：固定 17px 单行提示区始终占位（空时透明），悬浮只换文字，单行省略防折行。
- `761e426` 截图马克笔/马赛克笔画空洞：`stroke()` 在 `WidenPath` 后、`SelectClipPath` 前设置 `SetPolyFillMode(dc, WINDING)`，避免 ALTERNATE 把粗折线重叠轮廓抵消出洞；整笔单剪裁、单次上色与马赛克采样逻辑不变。
- `78da872` 贴图窗口十字光标：`resize::cursor` 原对 pinned 返回 None，`WM_SETCURSOR` 落到窗口类 `IDC_CROSS`。改为贴图未命中控件时箭头、命中 OCR/标注控件时手型；文字标注命中文本仍为 I-beam。

- 验证：`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过。未运行测试、CI、探针或程序；四项修复待用户实机确认。
- 此节记录源码修复当时的安装包状态；随后已于 19:00 重制 0.9.3 Setup 并纳入四项修复（见上节）。详见[交接](handoff.md#feedback-093)。

## 2026-12-17 · 前次重新构建含用量页的 0.9.3 Setup（已归档）

按用户「重新构建 setup 安装包」指令，在用量页源码 `34f715d` 上离线 Release 编译四个入口（`highlighter-native`、`highlighter-host`、`paste-lab` 的 `selection-toolbar` 以及独立 OCR 工作区的 `highlighter-ocr`），再用 `tools/setup/build.ps1 -VerifyPayload` 制包并以 7-Zip 解包核对载荷。未改版本号。

- [前次 0.9.3 安装包（已归档）](../dist/history/0.9.3-34f715d/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/history/0.9.3-34f715d/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · **31,768,543 字节** · 未签名。摘要为 `dda1db8b220910c324a57f96a628126bf0dd74f523dbf65692f35585b37ceece`，ProductVersion/FileVersion 为 0.9.3/0.9.3.0，`.sha256` 与包摘要一致。
- 包内含用量页源码、更新后的使用说明和此前四个 Release 入口；制包脚本报告 **Verified 14 payload hashes**。第三方声明覆盖 **284 个 crate、210 份文本**；geo-types v0.7.19 和 seahash v4.1.0 仍缺独立许可文件。
- 重制前的 41fc412 版本（29,575,751 字节、摘要 `79318405f6240794b6bf0f5e358d20708f58a126ee0c9b254bcf5fb785c13569`）原样移存 `dist/history/0.9.3-41fc412/`，保留安装包及原 `.sha256`。
- 未运行测试、CI、应用或安装程序，未安装、未推送；页面与安装体验仍待用户实机确认。

## 2026-12-17 · 用量页接入（本地未推送）

按用户指定优先级接手「工具设置 → 用量」，在不改版本号、不启动/安装/打包、不推送的前提下完成源码接入。一级入口达到 10/11，仅剩本地搜索。开发与有限测试均使用合成数据，未读取真实会话，未运行全仓测试、CI、探针、基准或 UI 自动化。

- 本地提交：`12e96dd` 宿主核心（授权设置、账本、时区、查询、价格）；`db8cf73` 三来源解析与增量扫描；`2437b05` 报表导出/快照导入；`e7bc6e6` 主窗用量页、三语文案与搜索入口；`adb10c0` 数据根迁移保留用量；`d247679` 扫描进度节流。收尾另含 `aa57a65` 清除旧备份、`7500499` 清除定位高亮、`53e2c24` 文档计数等小提交。
- 默认关闭，授权写入 `UsageEnabled`。未开启时只显示同意页和已存覆盖状态，不枚举日志。入口位于剪贴板历史之后、通用之前，Ctrl+K 可定位用量页面及其主要控制项。
- 实现 Codex、DeepSeek Harness、OpenCode 三来源的真实解析；文件级 stamp 增量（变更文件整文件替换贡献，未变文件复用），UTC 半小时桶、24 个月保留、只读源日志、匿名会话/项目 ID。仪表盘包含六项指标、趋势与悬浮说明、排行、小时/52 周热力图、最耗会话、技能与工具、每日表、价格编辑、快照和覆盖状态/清除；价格版本按生效日逐日计价。
- 有限测试：`cargo check -p highlighter-host --lib --offline`、`cargo check -p highlighter-native --bin highlighter-native --offline` 通过；`CARGO_TARGET_DIR=.tmp-usage-notes\target-dshopencode cargo test -p highlighter-host --lib usage:: --offline` = **20 passed / 0 failed**；`rustc --edition 2024 --test apps/ui/src/home/usage/format.rs` 后运行 = **14 passed / 0 failed**；另以原版固定合成夹具临时只读核对 11 桶/52,590 Token/conv 12，与 golden 一致。未运行 UI cargo 测试（既有 `clipboard/navigation.rs:312,315` 的 Stop 枚举变体缺失阻塞测试编译）。
- 未完成/差异：文件级而非字节/seq 级增量；DSH seed 桶层按明细规则过滤；30 分钟粒度沿用原版实为小时数据；价格编辑器为同页单条表单而非原版行内表格；趋势键盘可见提示和弹窗遍历未完全还原；来源区缺库字节数、时区显示为“本地时间”；用量未纳入可选备份模块，但数据根迁移会保留。
- 以上全部未实机确认：页面布局/响应式、滚动、对话框、深浅色、三语、自动刷新、进度、长日志性能及 Windows 时区 DST 换算都待用户安装后反馈。详见[用量页接入记录](handoff.md#usage-delivery)。

## 2026-12-17 · 0.9.3 本机 OCR、文档格式与历史副本交付

按用户指令拉取最新代码，在 `3a7be9e` 基础上同步 0.9.3 版本号与随包说明，集中编译四个 Release 入口（新增独立 `highlighter-ocr`），准备六份 OCR 输入并制包。安装清单为 14 项：原有 7 项、`highlighter-ocr.exe`、三份模型、ONNX Runtime DLL 和两份许可文本。补齐 `collect-notices.ps1` 对 rav1e 0.8.1 `PATENTS` 的 Windows-1252 解码，第三方声明收集才能完成。

- [0.9.3 安装包](../dist/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.9.3-x64.exe.sha256) · 29,575,751 字节 · 未签名。摘要为 `79318405f6240794b6bf0f5e358d20708f58a126ee0c9b254bcf5fb785c13569`。程序和随包说明截至 `41fc412`（源码基线 `3a7be9e`），使用说明与版本号为 0.9.3。根工作区和独立 OCR 工作区 `--locked` Release 编译成功；制包时核对 14 项包内文件哈希，安装包摘要与校验文件一致。第三方声明覆盖 274 个 crate、199 份文本，geo-types 0.7.19 和 seahash 4.1.0 缺独立许可文件。
- 四项资源清单输入的长度、SHA-256 与 [resources.json](../apps/ocr/resources.json) 一致；两份许可取自 microsoft/onnxruntime `v1.27.0`。未运行测试或 CI，未启动、安装或推送。0.9.3 使用效果待用户确认。
- 制包期间上游另推 `3dbad4b`，只改用量页跨设备交接文档；已变基合入，未改代码或随包说明，不影响包内文件。

## 2026-12-17 · 推送 0.9.2 后的源码

按用户后续指令将[以下两轮开发的 39 个提交](https://github.com/SherUnlocked-4869/Highlighter-Native/compare/bc22a16...2732cda)和本次交接记录推送到 `main`。下方保留开发结束时的状态。跳过测试和 CI，未构建、打包、启动或安装。最近交付仍为 0.9.2。

## 2026-12-17 · 本机 OCR 与文档格式

从 `807d150` 继续，程序截至 `fa39126`，开发版说明截至 `02c45d4`。无新增实机反馈，按用户指定优先级处理本机识别和设置。版本号、安装和 0.9.2 安装包未变。未编译、测试、运行 CI、打包、启动、安装或推送。

- 接入独立 PaddleOCR v4 中英移动版、Windows OCR 回退和可取消的共享识别。截图、剪贴板、文档、历史索引、表格和拆图使用同一入口。保留常见选区的彩色输入，竖向长图按行分段。
- 「文本识别」支持直接启用模块、运行状态、方向检测、预热、最低置信度和识别后操作。设置支持搜索、三种界面语言和备份恢复。
- 本机文档识别失败可按选区重试或手动输入。Markdown 保留标题级别、行内及独立公式，改进公式预览与线性复制。
- [安装清单](../apps/ocr/README.md)已更新，未准备或分发外部资源。实际加载、识别精度、交互和升级仍待实机确认。详见[本轮交接](handoff.md#本机-ocr-与设置)。

## 2026-12-17 · 0.9.2 后本地开发

从已推送的 `bc22a16` 继续。按功能本地提交，程序截至 `33724ed`，开发版说明截至 `f85c425`。未构建、打包、启动、安装、测试、运行 CI 或推送。0.9.2 仍为最近交付，新增内容待实机确认。

- 在待确认文档中追加截图，按来源框选和排序，确认后逐项识别。支持按原图定位结果、复制和导出多图 Markdown。
- 公式增加矩阵、根式、分段与上下标预览，无法转换时保留源码。本机识字按行联动原图和文字选区。
- 历史编辑可用 Ctrl+Shift+S 新建独立副本并切换编辑目标。保留冲突时的修改，限制含遮挡的底图保存。详见[交接记录](handoff.md#092-后本地开发)。

## 2026-12-17 · 0.9.2 处理 0.9.1 四项实机反馈

从 `0f0315c` 继续。贴图滚轮缩放调整定位与重绘，剪贴板搜索框改用统一圆角背景，截图增加悬停吸附、滚轮切换和单击确认。扩展鼠标划词查找路径。Winc Windows 选区接口仍有限制，未确认能在该编辑器自动弹出。见[交接记录和源码依据](handoff.md#091-四项实机反馈)。

- [0.9.2 安装包](../dist/Highlighter-Native-Setup-0.9.2-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.9.2-x64.exe.sha256) · 7,842,017 字节 · 未签名。程序和说明截至 `d82f678`。首次编译发现位图画布缺少新字段，补齐后完成三个 Release 入口的离线编译。包内 7 个文件及安装包摘要已核对。第三方声明覆盖 222 个依赖，seahash 4.1.0 缺独立许可文件。
- 按功能本地提交。未运行测试或 CI，未启动、安装或推送。0.9.2 使用效果待用户确认。

## 2026-12-17 · 0.9.1 处理 0.8.0 新增五项实机反馈

从 `78702cd` 继续，沿用上轮划词结果窗与剪贴板历史的共用控件。程序和说明截至 `f3d8a2c`，本地提交，未推送。

- 改进浮条抗锯齿和结果窗前置，剪贴板遇短暂占用时有限重试并允许刷新补读。调整托盘菜单，截图前由主窗确认隐藏，结束时按原状态恢复。任务栏与托盘共用嵌入图标。各项提交和剩余限制见[交接记录](handoff.md#080-新增五项实机反馈)。
- [0.9.1 安装包](../dist/Highlighter-Native-Setup-0.9.1-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.9.1-x64.exe.sha256) · 7,816,138 字节 · 未签名。三个 Release 入口离线编译，已核对 7 个包内文件及安装包摘要。第三方声明覆盖 222 个依赖，seahash 4.1.0 缺独立许可文件。未测试、运行 CI、启动或安装，实机效果待确认。

## 2026-12-17 · 按 0.8.0 实机反馈统一划词结果窗样式

`a12fe91` 将剪贴板历史的自绘标题栏、状态栏、输入框、内容边框、按钮与底栏用于划词结果窗。保留划词置顶、追问、引用、重新生成和复制对话。详见[交接记录](handoff.md#080-实机反馈与划词结果窗调整)。本次修改在 0.9.0 交付后本地提交，未打包、启动、安装、测试或运行 CI，实际效果待确认。

## 2026-12-17 · 0.9.0 划词、剪贴板与截图历史

从 `7408bc9` 继续，未收到新实机反馈。程序与随包说明截至 `1301e4b`，本地提交，未推送。一级入口仍为 9 / 11。

- 划词沿手势和焦点两条路径查找选区，保留非密码与点击复核。未改宿主监听，开机划词与 Codex 会话取词待确认。
- 剪贴板按记录恢复筛选位置，重开上一条文本或文件详情恢复滚动偏移，详情及已显示的识字结果高亮多处命中。
- 历史编辑器新增标注与成品样式可随修订重开。退出时提示未保存修改。标注用当前 Windows 账户保护，图片仍为明文，遮挡、马赛克和越界文字版本仅保留合成图。版本淘汰保留所需底图，批量导出移除标注块。范围和限制见[交接说明](handoff.md#090-划词剪贴板和截图历史)。
- [0.9.0 安装包](../dist/Highlighter-Native-Setup-0.9.0-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.9.0-x64.exe.sha256) · 7,757,277 字节 · 未签名。三个 Release 入口离线编译，修正批量导出后增量编译。NSIS 制包后核对 7 个包内文件及安装包摘要。第三方声明覆盖 222 个依赖，seahash 4.1.0 仍缺独立许可文件。按要求未测试、运行 CI、启动或安装，尚无实机确认。

## 2026-12-17 · 推送 0.8.0 源码并交接

用户要求提交并推送时，代码和交付记录均已提交。已把 `9d9a913..41f04d9` 共 444 个提交推送至 `origin/main`，核对远端和本地均为 `41f04d9`。此次跳过测试，仓库未配置 GitHub Actions。安装包仍在本机 `dist/`。推送后只更新[新会话交接](handoff.md#新会话从这里接手)与本记录。0.8.0 尚无用户实机反馈。

## 2026-12-17 · 0.8.0 界面语言与单文件加密备份

从 `88b8fba` 继续开发，程序及随包说明截至 `75ed168`。一级入口仍为 9 / 11，本地搜索和用量待接入。设备电量页已排除。

- 在「通用」接入简体中文、English 和繁體中文。设置搜索、主窗、托盘、划词、剪贴板、截图、贴图及识别窗口按需刷新。部分已有菜单需要重开，部分底层错误仍为简体中文。
- 在「系统与数据」新增 `.hnbackup` 分块加密导出、可选密码、导入预览和确认恢复。仅供当前 Windows 账户使用，不兼容原版 ZIP。保留目录备份。目录备份和恢复到本地的截图及识字文字仍为明文。
- 纳入下方 0.7.0 之后的本地改动和[六项实机反馈的修改](handoff.md#070-实机反馈与源码处理)。修复移除托盘快捷键菜单后遗留的编译错误，更新快捷键、代理和备份说明。新包实际效果待用户确认。
- [0.8.0 安装包](../dist/Highlighter-Native-Setup-0.8.0-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.8.0-x64.exe.sha256) · 7,678,019 字节 · 未签名。摘要为 `061cb61a6c21e7df93ec5a49c86a2caab4a7d2710cdfe857f10ea2a628cb5099`。
- 本轮按用户指令做有限编译检查和里程碑制包。三个入口离线检查和 Release 构建完成，NSIS 解压后 7 个文件哈希均匹配，安装包 SHA-256 与校验文件一致。第三方声明覆盖 222 个依赖，seahash 4.1.0 缺独立许可文件。未做功能测试，未启动应用或安装包，未安装、未推送。
- 2026-12-17 11:35 在当前工作区按 `41f04d9` 重建 0.8.0 安装包，7,678,019 字节，SHA-256 `061cb61a6c21e7df93ec5a49c86a2caab4a7d2710cdfe857f10ea2a628cb5099`。7 个解压文件逐一哈希匹配，摘要与校验文件一致。同一源码的两次构建摘要不同，当前 `dist` 以新校验文件为准。

## 2026-12-17 · 调整后续开发范围

按用户要求排除设备电量页。一级入口已接入 9 个，计划总数由 12 个调整为 11 个，待接入本地搜索和用量。此次只更新文档，未新增页面或变更安装包。下方保留各版本当时的统计，后续工作见[新会话交接](handoff.md#后续优先级)。

## 2026-12-17 · 0.7.0 之后的本地开发

从 `e59b39f` 到 `cdd76ec`，本地新增主窗皮肤与有限的自定义 CSS、按需启动的翻译代理、未完成备份清理、截图历史版本和剪贴板双向翻页。补齐剪贴板预览与识字窗口的标题栏拖动，并延续重新框选时的主窗隐藏状态。代理默认关闭，截图修订保存合成图片。详见[本轮改动和使用限制](handoff.md)。未编译、测试、启动、制包或安装。实际交付仍为 0.7.0，六项反馈的修改尚待用户实机确认。

## 2026-12-17 · 0.7.0 实机反馈

用户已使用 [0.7.0 安装包](../dist/Highlighter-Native-Setup-0.7.0-x64.exe)，反馈窗口调整大小时抖动有所改善但仍明显，另有划词、标题栏拖动、托盘菜单、截图遮罩和隐藏主窗问题。[六项反馈及源码处理](handoff.md)均已记录。本轮未编译、测试、启动、打包或安装，改动效果待实机确认。

## 2026-12-16 · 0.6.0 已制包

[0.6.0 安装包](../dist/Highlighter-Native-Setup-0.6.0-x64.exe) · [SHA-256](../dist/Highlighter-Native-Setup-0.6.0-x64.exe.sha256)。本版包含对用户 0.5.1 反馈的工具栏图标、悬停闪烁、贴图边界、截图翻译和标注整屏闪烁的修改，新增通用与系统设置，补齐部分划词、剪贴板、截图保存和历史操作。按已确认范围统计，12 个一级入口接入了 9 个。只为交付编译和制包，未测试、启动或安装。实机效果待用户确认，详见[交接文档](handoff.md)。

## 2026-12-16 · 0.5.1 已制包

[0.5.1 安装包](../dist/Highlighter-Native-Setup-0.5.1-x64.exe)包含 0.5.0 的功能。根据用户安装 0.4.0 后的反馈，修改两处标题栏拖动、三类窗口缩放、剪贴板默认尺寸和重开恢复、截图遮罩及工具栏指针，共 9 项。只做交付用编译和制包，未运行测试，实机效果待用户确认。详见[交接文档](handoff.md)。

按当时统计范围，原版一级导航去掉录屏后共 14 项，0.5.1 已接入 7 项。首页截图分组 11 个动作均有对应实现。各页面仍有功能差异，覆盖数不代表完整重写的比例。

## 2026-12-16 · 0.3.0 已制包

[0.3.0 Release 安装包](../dist/Highlighter-Native-Setup-0.3.0-x64.exe)及[摘要](../dist/Highlighter-Native-Setup-0.3.0-x64.exe.sha256)已提供，保留 0.2.0 和历史版本。新增主窗模型配置、划词翻译解释与自定义功能、剪贴板容量与预览操作、截图翻译、成品样式和拆图。仅做交付编译及制包，未测试、启动或安装，实机效果待用户确认。详见[当前交接](handoff.md)。

## 历史记录 · 开发版拒收时的实机反馈与交接

**以下是用户拒收开发版时的记录。** 不再执行阶段 A 测试、运行历史命令、等待长测或按旧工期排程。以用户实际安装和操作反馈为准。详见[新会话交接](handoff.md)。

| 用户遇到的问题 | 下一步需要实现 | 状态 |
|---|---|---|
| 安装完成后没有主界面 | 统一安装完成、快捷方式、普通启动和已有实例唤起。打开真实首页，单屏也能使用 | 待开发 |
| 托盘左键单击无响应 | 按原版单击截图、双击首页处理，避免两种动作同时触发 | 待开发 |
| 托盘右键菜单跳到副屏 | 跟随点击位置并限制在当前显示器工作区 | 待开发 |
| 截图工具栏大量缺项 | 先补对象编辑、样式和标注，再接通贴图、识别与输出动作 | 待开发 |
| 新贴图自动穿透 | 默认可操作，右键只开菜单，明确选择后对单图生效，单图可恢复 | 用户已反馈，触发原因未确认 |

本次只更新文档，未修改程序或安装包。上次提供的是 r2，用户实际安装的构建号未确认。下列内容按当时版本留档，其中的“当前”“通过”“下一步”和操作命令均不适用于本次交接。

<details>
<summary>查看历史开发、交付和观测记录</summary>

## 三工具联动 · 后台收录、预览与焦点

2026-12-16 · 本地 `target/release/highlighter-host.exe`，另两个程序放在同目录。此批变更晚于安装包 r2。未重新打包或安装。

- `113f739` 图片识字在途时，切换预览再回到同一图片并明确请求，复用同一任务。只打开预览、移除原图、清空或切换到其他条目时不显示过期结果。仍然只允许一个运行任务和一个待处理编号。
- `2f71a2d` 监听、划词「收录」、截图「收图」不再顶掉当前选中项。按条目编号保留预览和首行滚动位置，首行被淘汰时退回选中项。点「查看新项」或按 Ctrl+J 跳到当前筛选中最新收到的其他条目。手动收录结果迟到时尊重后续选择。移除当前条目时撤销未完成的手动收录，删除或从置顶分类移出后就近选择。首尾键可定位尚未测量的行。
- `ae58e7d` 托盘启动面板时先不抢前台。显式唤起在子进程、窗口和焦点仍匹配时最多等 2 秒，50 ms 临时定时器只在未就绪时运行。最小化窗口只发一次非激活恢复。过期回执不隐藏原图，前台切换被拒时尝试无激活恢复。保存中的原图与保存失败提示单独保护，放不下的贴图提示转至托盘菜单。
- **编译与自动化**。合并检查首次因搜索框通知的 Rust 借用冲突在编译时中止，6.431 秒，未运行用例。将输入状态分支改为互斥后，`focused_a_` 两个宿主和四个面板纯逻辑用例合并一次通过，3.214 秒，两次上限各 149 秒。开启 `input-probe` 编译，没有启动其入口。三个默认 release 目标编译通过，9.263 秒，上限 146 秒。
- **实机与未测**。未打开任何可见窗口，未读写用户剪贴板。未实测系统前台限制、最小化恢复、输入法、实际 OCR 调度、托盘提示、跨 DPI 布局或物理键鼠。两次焦点检查之间短暂离开又返回同一输入框可能无法识别。尚无剪贴板从启动至真正可输入的冷开 p95 证据。未进行全量回归或 Clippy。

## 可选安装目录 · Windows 11 x64 Setup r2

2026-12-16 · `dist/Highlighter-Native-Setup-0.1.0-r2-x64.exe`，4,446,855 字节，未签名。SHA-256 为 `9b75bb7530da688903938eae258eb777fd3f5931380e7675f9756a8113fda6de`。初版和校验文件保留。

- `1dd4d72` 安装向导在快捷方式选择后显示可编辑路径和「浏览」，默认读取上次安装位置。首次和更新均以最终选定位置为准。检查路径父级、同名文件和安装登记。确认迁移后先部署新程序并更新入口，再按清单清理旧程序，原截图保留在旧目录。卸载时核对当前路径和登记位置。
- `72deeb1` 贴图 Ctrl+滚轮按指针缩放，Ctrl+0 恢复 1:1。各窗口独立累计滚轮增量。25%–400% 分档，短边至少 8 像素，受工作区限制。回到 1:1 时原图可能大于当前屏幕。复用已合成的位图，复制、保存、收录保持原分辨率。
- `b812591` 浮条仅在本次进程存活时订阅来源 GUI 线程的变化通知。原到期定时器复核窗口、焦点和光标几何。提交前检查排队的取消请求。自绘控件未报告变化且位置相同时，仍依赖点击后的 UIA 复核。
- **编译与自动化**。三个 release 程序通过，7.823 秒，上限 155 秒。两项新增 `trial_a_` 逻辑用例合并一次通过，1.971 秒，上限 132 秒。NSIS 离线封包并核对 7 个文件哈希通过，6.444 秒，上限 165 秒。seahash 独立许可原文缺项同初版。
- **目录页核查**。环境策略拒绝了独立路径验证程序的生成与执行命令，未运行。改为只读解析成品。首次解析已定位第三页目录对话框 103，但检查脚本误设页数为 5，实际连同内建完成页为 6，断言失败。后续单独解析 PE 对话框资源，确认编辑框 1019 可见、启用、非只读，浏览按钮 1001 可见且启用。
- **实机与未测**。未运行安装器。实际目录输入、迁移、回滚、卸载、跨屏物理缩放、第三方控件事件及复制均未实测。未重跑旧用例或接触用户剪贴板。阶段 A 仍未整体验收。

## 本机试用 · Windows 11 x64 Setup 初版

2026-12-16 · `dist/Highlighter-Native-Setup-0.1.0-x64.exe`，4,437,202 字节，未签名。SHA-256 为 `8487a93bacdd125c25ad9b7c4e13bb1ca75c98729c550f73b195593901216a08`。

- `b3fb8f4` 托盘加载蓝底黄笔图标，快捷方式通过 `--show-tools` 在首次和再次启动时打开菜单。无扩展副屏时保留连接提示与退出项。
- `adb504c` 中文 NSIS 安装向导，当前账户独立目录、开始菜单、可选桌面入口和卸载项。检查系统、x64 运行库和宿主互斥量，先暂存再替换程序文件。卸载只移除指定文件，保留 Screenshots。见[使用说明](tools-guide.txt)。
- **编译**。三个默认 release 程序离线编译通过，7.576 秒，上限 155 秒。**自动化**。打包与解包检查合并一次通过，6.745 秒，上限 165 秒。三程序、图标、使用说明、GPUI 许可和第三方声明共 7 个文件 SHA-256 逐项一致，列出 Uninstall.exe。未重跑既有功能测试。
- **依赖声明**。收录 216 个第三方包，160 份去重文本。seahash 4.1.0 的独立许可文件缺失，原仓返回 HTTP 403，保留 Cargo 声明、作者、提交号和标准 MIT 条款，公开发布前待复核。
- **实机与未测**。本轮按用户要求交付安装包供自行安装，没有运行 Setup、安装后托盘或卸载程序。首次安装、覆盖更新、失败回滚、卸载保留内容和三项工具的物理操作未验收。未操作原版、真实剪贴板或第三方窗口。

## 截图文字编辑、划词定位与剪贴板键盘导航

2026-12-16 · `target/release/highlighter-host.exe`，配套同目录的浮条和面板。保留现有便携包及受控投递开发构建。

- `a9398a8` 截图标注按扩展字素退格，组合重音、变体选择符、带肤色或连接符的表情一次删除并可一次撤销。复用工作区已锁定的 Unicode 分段库。
- `4670acb` 划词浮条优先按上、下、右、左寻找不遮挡位置。单行放不下再试 206 × 78 DIP 双排。绘制和命中共用按钮边界，无法安全放置时不显示。
- `494c86c` 剪贴板 Tab 与 Shift+Tab 遍历可见控件。分类和虚拟列表各用一个焦点，列表提供当前行、位置及总数。支持首尾、列表翻页和预览内滚动。动态按钮消失后恢复焦点。Enter 根据焦点分发，保留按钮自身的键盘操作、搜索框的空格输入和复制前的原焦点复核。
- 新增 `keyboard_a_` 三项纯逻辑用例合并一次通过，含编译 7.438 秒，上限 134 秒。范围为退格及撤销、负坐标与 200% 缩放下的位置和按钮命中、按键分发与翻页边界。三个默认 release 程序构建通过，6.425 秒，上限 158 秒。未做窗口实测、物理键鼠、输入法、读屏、混合 DPI、系统复制粘贴或性能测量。未重测旧路径，未运行全量回归、Clippy 或打包。

**阶段 A 仍未整体验收。** 沿用[第五轮的选型结论](benchmarks/stage-a-round5.md)，GPUI 0.3.0、独立 UI 关窗即退及 Win32 特殊窗口保持不变。上述逻辑用例没有覆盖操作系统的实际焦点和读屏行为。剪贴板冷开至可输入的 400 ms 目标也不能用[主窗或热重开数据](benchmarks/stage-a-round3.md)代替。真实输入及显示条件、可用隔离环境和同配置对照仍有缺口。

## 贴图与划词操作保护、复制识字文字、受控粘贴

2026-12-16 · 三工具 release 入口 `target/release/highlighter-host.exe` 截至 `d9e9464`，后续隔离投递开发构建为 `da5416c`。第五版包原样保留。

- `d03ac08` 贴图保持位图尺寸。实际移动时在最近工作区保留每轴最多 24 像素可拖区域，初始位置不变。原生拖动过程中禁止嵌套输出。右键穿透必须在同一贴图上按下和松开，失焦或丢失捕获取消。静默实验直接调用穿透切换，未验证物理按键。
- `28608f3` 划词浮条在离开按钮、失去捕获或观测到 Shift 状态变化时取消按压，返回按钮不恢复。沿用原有 80 毫秒定时消息，两次采样间又恢复的短暂变化仍可能漏检。
- `d9e9464` 识字文字可直接复制，绑定原图编号、预览版本和复制时的前台与剪贴板状态，失效时不改发原图。监听排除面板自己的发布序号，停止记录、切换格式、清空或关窗后作废旧任务。已进入系统延迟呈现的调用可能稍后才返回。大图最多采样 64 KiB 做去重预筛，碰撞仍逐字节比较。长文搜索跨条目复用临时缓冲。
- 五项新增无窗口用例一次运行 `interaction_a_` 全部通过，覆盖贴图边界、浮条按压中断、复制目标区分、监听取消和图片采样碰撞。含编译 7.360 秒，上限 132 秒。三项 release 程序编译通过，6.245 秒，上限 150 秒。
- `da5416c` 把副屏 GPUI 的选中条目与受控多行 EDIT 接通。先经同目录继承管道校验，仅允许尝试一次 UUID 新站。自有窗口站核验失败立即退出，面板禁用收录、监听和系统复制。先选定脱敏文字，再打开图片待 OCR 在途时发送该编号的固定文字。子进程校验两框、原选区、所有者和序列号，投递一次 WM_PASTE 后核对全文、光标、对照框和剪贴板。主进程再确认前后 OCR 状态、识别结果和子进程成功退出。丢失回执不重发。此入口不处理任意选文或第三方窗口。
- 仅编译开发入口 `cargo build --locked -j 3 -p highlighter-native -p paste-lab --features highlighter-native/input-probe --bin highlighter-native --bin clipboard-probe`，通过，7.774 秒，上限 166 秒。宿主控制子进程存活上限 20 秒，面板场景时限 12 秒。隔离条件未变，未启动该入口，未创建窗口站。以后具备独立条件时须同时有 `private_edit=confirmed` 和成功退出，不能将编译或旧内存投递记作实机通过。
- 未运行副屏实机、真实取词和复制粘贴、混合 DPI、性能对照、全量回归及 Clippy，未重打包、安装或推送。

## 选区调整、划词查历史和按识字结果找图

2026-12-16 · `24d53e2` · 第五版便携包 `dist/Highlighter-Native-0.1.0-tools5-win-x64.zip`。完整解压后运行 `highlighter-host.exe`。三程序新增两种会话消息，勿混用旧版。

- 截图未标注时可用八个手柄调整，Ctrl+拖动平移，松开时确认，最小 8 × 8。截图或可交互贴图按 Ctrl+Shift+I 仅收图，不触发 OCR、不隐藏原窗口、不抢占其他预览。
- 划词「查历史」将单行查询送到面板，去除首尾空白后限 256 个 UTF-16 码元。查询只替换搜索词并回到全部类别，不插入历史。面板确认后若来源失效则不请求前置，查询可能已经生效。
- 面板 Ctrl+1 至 5 保留搜索词并按分类过滤，Ctrl+F 选中搜索词。图片复用本次会话的识字结果，文字缓存共 256 KiB，空间不足时只在当前预览显示。直接收录不匹配当前分类或搜索时拒收。
- 一次 release 定向 `workflow_a_` 覆盖手柄、分类及识字搜索、划词查询限制、匿名管道消息区分，4 项通过，含编译 5.425 秒，上限 128 秒。三个 release 目标构建通过，4.517 秒，上限 165 秒。仅打包一次，核对 x64 及包内 6 个文件散列，耗时 0.726 秒。ZIP 共 6,500,980 字节，SHA-256 为 `1a76ba7847338ebf25c759b8c3f7164c4af1c168749f3b019ec272ea3223bd34`。
- 未打开实机窗口，未测物理拖动、真实取词与面板前置、系统剪贴板、跨 DPI 和性能。未运行全量回归或 Clippy，未签名、安装或发布。

## 截图文字、划词重选和复制收起

2026-12-16 · `target/release/highlighter-host.exe`，配套使用同目录的界面和划词浮条。阶段 A 继续，旧包未变。

- `f0d077b` 截图 F8 可定位当前单行文字，Shift+单击另起一处，每处至多 256 个 UTF-16 码元。移动和新增可撤销。超出选区的文字会提示截断。预览、贴图、复制、PNG 和识字共用合成顺序，实心遮挡置顶，贴图不再保留被盖文字。按客户区光标位置请求[输入法组合窗](https://learn.microsoft.com/en-us/windows/win32/api/immdev/ns-immdev-compositionform)和[候选窗](https://learn.microsoft.com/en-us/windows/win32/api/immdev/ns-immdev-candidateform)定位，实际效果取决于输入法。
- `1583de5` 划词浮条尚在时再次按 Ctrl+Shift+F8，等待旧进程退出，只处理最后一个两秒内仍有效的目标。没有新增轮询。已经开始的复制或收录继续完成。
- `40982b1` 面板 Ctrl+Enter 仅在复制成功且操作、条目、原窗口与控件焦点仍匹配时请求最小化。保留监听开关和会话，用户决定粘贴位置。
- 一次 release 定向 `live_tools_` 验证合成位图文字与遮挡、重选请求和最小化条件，3 项通过，含编译 7.652 秒，上限 145 秒。三个 release 程序构建通过，4.413 秒，上限 160 秒。未做实机输入、真实取词、系统复制粘贴、窗口恢复、回归、性能测试或打包。

## 阶段 A 三项工具同屏与图片优化

2026-12-16 · [同屏观测、后续改动和验证记录](benchmarks/tool-overlap.md) · [新会话交接](handoff.md)。最新代码截至 `58b059e`，入口 `target/release/highlighter-host.exe`。原第四版便携包未更改。**阶段 A 仍未整体验收。**

- **副屏实测**。在 `40bd477` 上一次打开三张合成贴图、非激活浮条及 GPUI 面板。检查两张穿透、关闭首张后恢复第二张、第三张图片收录回执与 OCR 派发，0.497 秒退出。合计瞬时私有提交 89.58 MiB。恢复键注册用模拟接口，未触碰系统剪贴板或真实选区。
- **后续实现**。直接收图省去宿主打包与接收端解码时的两处整图复制。PNG 在保存线程按行转换。划词返回后复核虚拟控件状态，面板防止重绘后误移除。手动预览后台缩放，预览和识字各只排队最新一项，置顶保留识字结果。
- **编译与自动化**。三个 release 目标通过。7 个新增定向用例最终通过。宿主释放用例初次因旧句柄类型断言失败，补齐缺少的 API 导入后仅复查这一路径，删除成功且旧位图信息不可读。严格 Clippy 的定向修正和复查早于最后几项变更。
- **未测**。同屏数据早于优化，不能推导内存降幅。没有重测窗口操作。第三方 UIA、物理热键、跨 DPI、真实复制和系统粘贴仍缺证据。

## 阶段 A 三项工具第四版

2026-12-16 · [复制保护和多张贴图恢复](benchmarks/tool-gestures.md) · [操作说明](tools-guide.txt) · [新会话交接](handoff.md)。代码截至 `b229ec8`，本地入口 `dist/Highlighter-Native-0.1.0-tools4-win-x64/highlighter-host.exe`。**阶段 A 未整体验收。**

- 截图取消过期的手势。多张穿透贴图共用 Ctrl+Shift+F10，也可从托盘恢复鼠标操作。划词从热键到面板转发复核原始焦点。面板从按下到复制检查原条目、窗口、控件、序号和剪贴板所有者。
- 6 项新增无窗口用例通过，三个 release 目标编译通过。定向严格 Clippy 覆盖复制保护，早于共用恢复键变更。本批没有实机输入或系统剪贴板验证，旧记录不外推。

## 阶段 A 三项工具第三版

2026-12-16 · [直接收录与一次性验证](benchmarks/session-transfer.md) · [操作说明](tools-guide.txt) · [新会话交接](handoff.md)。代码截至 `e6c4e98`，解压版入口 `dist/Highlighter-Native-0.1.0-tools3-win-x64/highlighter-host.exe`。**阶段 A 未整体验收。**

- Ctrl+Shift+O 把当前带标注选区或可交互贴图送到面板并启动本机识字。符合条件时隐藏原窗，托盘或已启用的 F1 可恢复。划词浮条新加「收录」保留原文。这两条路径不经过系统剪贴板，不写临时文件。
- 4 项新增定向测试、1 个副屏联合场景、定向严格 Clippy 和三个 release 目标均通过。联合场景只覆盖合成内容、同一子进程内的面板回执、识字派发与关窗。快捷键、真实点击、恢复交互、实际粘贴与跨屏焦点未验收。

## 阶段 A 三项工具第二版

2026-12-16 · [最新验证及缺口](benchmarks/tools-media.md) · [操作说明](tools-guide.txt) · [新会话交接](handoff.md)。代码截至 `1602f5e`。本地解压版入口 `dist/Highlighter-Native-0.1.0-tools2-win-x64/highlighter-host.exe`。**阶段 A 未整体验收。**

- 实现文字、DIB 和 Unicode 文件列表收录，缩略图与预览、图片本机识字、保留原图另存文字。三个工具均可请求跳过历史。混合收录和监听默认关闭。
- 最终三个 release 目标一次编译成功，4.366 秒。新增 6 项混合历史和格式测试、1 项排除标记故障测试、1 项自有 EDIT 的 UIA 测试通过。未重跑第一版用例。
- 另在副屏完成 GPUI 面板与本机 OCR 联合场景，原生 EDIT 收到一次文字且对照框未变。截图编辑与 PNG 落盘命令退出 0，未留存逐条测试输出。未接触用户剪贴板、外部选区或全局输入。实际系统粘贴和第三方操作仍待验收。

## 历史记录 · 阶段 A 截图、划词与文字剪贴板

2026-12-16 · [本轮说明与验证](benchmarks/desktop-tools.md) · [新会话交接](handoff.md)。代码截至 `2d2cbce`。启动本地 `dist/Highlighter-Native-0.1.0-tools-win-x64/highlighter-host.exe` 并右键托盘图标。三个快捷键默认关闭。两小时录制根因和八小时托盘终态已按要求搁置。**阶段 A 尚未整体验收。**

- 开发完成可撤销标注、实心遮挡、像素放大与微调、PNG、贴图恢复保护、按需划词浮条、会话文字剪贴板和受控编辑框投递保护。
- 编译与自动化分开统计。四个相关 release 目标一次构建成功，39.481 秒。19 个新增定向用例各通过一次。静态检查曾报像素切片和字符串分配，修正后完成相关检查。后续代码只做审查及编译。
- 实机仅运行一次真实副屏 GPUI 文字面板，3.961 秒，合成样本的 9 个检查点通过。未读写用户剪贴板。真实快捷键、鼠标穿透、输入法、第三方取词、落盘与系统投递仍未测。

## 历史记录 · 阶段 A 第五轮

2026-12-16 · [第五轮交付、缺口和判定](benchmarks/stage-a-round5.md) · [新会话交接](handoff.md)。**阶段 A 未整体验收，未进入 B**。六个工作区成员默认 release 构建通过，9 个定向新用例通过，含一次副屏故障注入。本地未签名样机为 `dist/Highlighter-Native-0.1.0-stage-a5-win-x64.zip`。第三轮原件保留。

- **A-01 [宿主与 UI 回收](benchmarks/host-ui-lifetime.md)**。每个独立 UI 创建时加入专属 Windows 作业。临时宿主被强停后普通和保温两个模拟子进程都退出。另测真实保温窗口打开时正常关闭宿主，40.930 毫秒后两进程均以 0 退出。受限父作业和真实宿主强停待验。
- **A-02 [组合输入回滚](benchmarks/ime-cancellation.md)**。搜索和字号框在取消或失焦时恢复组合前的文字及选区方向。并行编译曾因宿主文件未落盘中止。补齐后新用例只执行一次并通过，真实输入法、焦点切换和读屏待验。
- **A-05 [WGC 帧池保护](benchmarks/wgc-pool-guard.md)**。首个 HRESULT 不再被后续结果覆盖，GPU 映射与校验共用取帧时限。无窗口定向测试 3 项通过。真实设备移除尚未测。
- **A-05 [副屏关闭图卡](benchmarks/motion/source-loss.md)**。一次真实窗口中断。WGC 报通知超时，图卡单独报告关闭，录制保留失败。编码器正常退出，含预热的 181 帧与 CSV 全部吻合，尾部无损失。此项与旧长测分开判断。
- **A-05 [恢复副本定位回放](benchmarks/motion/recovered-prefix.md#从恢复副本的中段定位回放)**。定位到 21 分 20 秒，副屏静音回放 3 秒。解码 180 帧，绘制 45 次，未访问旧失败目录。
- **A-05 [恢复保护](benchmarks/motion/recovered-prefix.md#恢复后续审查)**。拒绝多余轨道，持锁发布，管道卡住时先终止外部进程并留出清理时间。3 个新样本通过，未重跑历史恢复。
- **A-05 [断流录像副本已恢复](benchmarks/motion/recovered-prefix.md)**。一次 release 编译和实际恢复共 6.73 秒。独立副本 `dist/partial-motion-28436.webm`，含预热的视频包跨度 42 分 41.650 秒。原件和副本双轨压缩数据摘要一致，逐包核对时间戳，抽解尾部 159 帧及首尾脉冲。末槽为 153638，最后 8 槽未恢复。未全片解码，原两小时测试仍失败。

## 阶段 A 第四轮故障修复

2026-12-16 更新。**阶段 A 未整体验收，未进入 B**。运行说明见 [README](../README.md)。保留[第二轮实测与缺口](benchmarks/stage-a-round2.md)和[首轮数据](benchmarks/stage-a.md)。以下记录按开发时间排列，较早记录中的待办以此处为准。

[第四轮修复与验收状态](benchmarks/stage-a-round4.md) · 定向编译和 13 项新增自动化用例所在命令均退出 0，副屏完成两项窗口实验和一次并行预览。格式通过。工作区严格 Clippy 曾报预览行切片写法，修正后只复查 motion-lab 通过。未重新构建整个工作区、执行整套回归或打包。

[第三轮报告和判定](benchmarks/stage-a-round3.md) · 本地未签名样机 `dist/Highlighter-Native-0.1.0-stage-a3-win-x64.zip`。工作区 66 项自动化测试、格式、全特性全目标严格 Clippy、debug 和 release 通过的记录仅适用于第三轮。

**历史说明**。当时采用过五分钟上限，现已停止测试。以下旧命令不执行。新会话以[交接文档](handoff.md)为准。

1. **A-05 断流仍判失败**。复核 `dist/stage-a3-evidence/paced-2h/motion-28436/` 两份日志及上级 runner.err。13:59:24 报 `WGC missing verified frame, rejected=7`。153,600 槽内缺 56，之后两次间隔各缺 1 和 9。末条 153646，按 CSV 与统计点合计 153,647 槽缺 66。槽 153491 → 153533 源时间跳过 711.047 ms，后者写管道及留存前帧用 134.285 ms。只能确认断流前有卡顿。7 为累计值，旧日志无法区分最后一次通知超时、断开、校验失败或图卡异常。首次 long-2h 的音频管道错误另计。
2. **已实现断流诊断与收尾**。每次取帧独立统计通知、无效标记、越界帧号、重复和倒退时间戳，区分 WGC 目标关闭及通道断开。失败保留最后有效槽、已写 CSV 进度、生产端最后绘制编号、线程退出原因和编码器状态。先关闭输入并显式刷新 CSV，保留部分 WebM，异常收尾允许编码器写尾，超时终止回收。原取帧两秒期限、缺槽记账和成功审计要求均不变。
3. **编译与自动化**。一次 `cargo test --locked -p hl-recorder --bin motion-lab stream_fault` 编译及运行退出 0，约 1.12 秒，限时 150 秒。筛选 3 项新增无窗口用例，覆盖通知和拒绝、帧号与图卡退出、模拟子进程正常读完和阻塞回收。启动器未转发逐项输出。未重录、未对失败目录跑成片审计，未确认实机根因或两小时稳定性。
4. 第二轮纯宿主八小时采样本次读取时仅有启动标记和约 7,921 秒数据。仅查已有 `dist/stage-a2-evidence/tray/tray-1797393265.txt` 和同名 CSV，不等待、轮询或重启。未取得完整 28,801 行、成功退出及资源趋势证据前不计通过。
5. **A-05 [恢复原件保护](benchmarks/recovery-guard.md)**。hl-recorder 从读取到发布保持独占只读，重封装比对音视频各自的压缩数据摘要。一次 debug 编译与两项新增自动化退出 0，含无窗口 FFmpeg 合成截尾。历史实机强停仍为 103/105 帧，未复测强停、真实写满或断电。
6. **A-05 [断流文件只读检查](benchmarks/motion/failed-prefix.md)**。已新增 `--inspect-prefix`。一次 debug 编译和实样检查共 2.72 秒。153,647 个计量槽收到 153,581，缺 66。另有 60 槽预热，文件内可读视频包比含预热的槽数少 8。两者口径不同，不叠加。未解码，仍判两小时失败。
7. **A-05 [音频设备变更保护](benchmarks/audio-device-guard.md)**。默认端点改变时停止实验，保留失败阶段和错误码，不自动打开新麦克风。定向 debug 编译、3 项无设备故障注入通过。250 ms 检查间隔内切换又恢复可能漏报，未触碰实际设备。
8. **A-04 [内存粘贴与 OCR 并发](benchmarks/clipboard-memory-overlap.md)**。两工具 debug 编译与一次无窗口实测通过。单个 Windows OCR 请求期间，文本、DIB、文件列表各一次进程内 WM_PASTE 获确认，最终文本精确匹配。不涉及系统剪贴板。
9. **A-05 [编码器降级](benchmarks/motion/encoder-fallback.md)**。自动选路会在创建图卡前验证硬编，失败后再验证软编。无窗口故障注入 1 项通过，未模拟真实显卡故障。

| 阶段 | 代码和证据 | 尚需完成 |
|---|---|---|
| A-01 | 单实例宿主、6 组旧版配置、进程树 CPU/GPU 与指定目录采样。8 小时纯宿主长测已启动 | 首先落实可隔离自启动和显示器的 5.2.1 对照环境。补同机同开关、系统呈现、真实热键、集显机、Explorer 重启、休眠及长稳判定 |
| A-02 | [跨段选择](benchmarks/text-selection-stage-a.md)、[滚动](benchmarks/text-selection-scroll.md)、[IME 定位](benchmarks/ime-geometry.md)、[回收边界](benchmarks/warm-boundary.md)。[两项显式实验](benchmarks/warm-graphics.md)定向 release 与副屏验证通过。空闲释放图形会话私有提交少 38.2 MiB，重开到筛选多 114.945 ms。单独关闭过渡后快速重开计数可见由 264.455 降至 26.705 ms | 两组仅单样本。真实 IME、读屏、前台帧时、设备故障恢复、长期增长仍待验收 |
| A-03 | 100 次回收与两批 100 轮 GPUI 联测、[负坐标和复制前 DIB](benchmarks/surface-edges.md)、100 次受控跨进程 UIA。[跨屏贴图](benchmarks/pin-display-transition.md)修正拖动起点、保留物理像素并关闭失效编辑器。宿主编译和新增坐标单测通过 | 实机混合 DPI 拖动与热插拔、真实 F1 至首帧、第三方选区和焦点、实鼠穿透、复制完整链路 |
| A-04 | OCR 在途 300 次、[三种格式内存投递](benchmarks/clipboard-round3.md)、[两种字体识别](benchmarks/ocr-round3.md)。[七段数字独立判读](benchmarks/ocr-seven-segment.md)两目标编译、3 项新增自动化通过，9 种七段图匹配、24 种普通文字图均拒识 | 原 Windows OCR 七段图 54 次失败保留，真实数码管未验。[144 次窗口站创建](benchmarks/clipboard-station.md)均失败，错误 5 / 183。真实系统粘贴、权限和用户新复制保护仍缺 |
| A-05 | WGC 窗口、区域、整屏、10 分钟片段、双路音频与[暂停校验](benchmarks/av-pause-2026-12-16.md)、[异常恢复](benchmarks/recovery-2026-12-16.md)、[限额故障](benchmarks/disk-fault-2026-12-16.md)、[动态帧复核](benchmarks/motion-audit-2026-12-16.md)。[1080p60 并行预览](benchmarks/motion/live-preview.md)定向 release 与副屏单次 10 秒实测通过，600 槽缺 1，预览 150 次 | 真实有声双路及回放、设备切换、物理同步、实际磁盘写满、4K、长期预览并行、两小时长录 |
| A-06 | 初步保留 GPUI、原生特殊窗口、独立可回收 UI。样机压缩包在本地 dist 下 | 上述阻断项通过后再决定是否正式采纳和校准工时。当前没有足够的已验收任务样本，不外推执行速度 |

第二轮格式、全特性严格 Clippy、工作区 debug 和 release 编译及 16 项自动化测试通过。实机证据只适用于各行注明的范围。原版只读，未安装、未推送、未改变用户自启动。

首轮 9 项自动化测试通过。录制期间一次 release 重建因运行中的 exe 被锁失败，录制结束后重建通过。首轮独立分发目录完成 30 次启动与 100 次菜单探测、各模式两次开窗、中文筛选截图以及 10 分钟合成音画首尾复核。

## 2026-12-16 · A-01 宿主

- 已实现独立 Win32 消息循环、会话内单实例、托盘、重建消息、可选热键和副屏 GPUI 启动。默认不接管热键。测试实例与交互实例隔离。
- 自动化通过 cargo test -p highlighter-host 和 Clippy。两轮启动分别覆盖无热键与冲突，四个并发重复实例退出，原进程可响应并正常关闭。审查后改为在销毁 HWND 前移除图标和热键。
- 尚未验收实际菜单点击、Explorer 重启、睡眠唤醒、F1、打开 UI 后随宿主退出及 8 小时长稳。下一步采样、界面及关键路径验证。

## A-01 采样工具

- `hl-bench launch` 分三轮启动 30 个 release 进程，检查 Ctrl+Shift+F11 注册结果和菜单构造，另做 100 次热探测。原始数据见 [native-host.csv](benchmarks/native-host.csv)。p95 分别为 16.051 ms 和 0.146 ms，无失败。没有测实际点击到首帧或 F1。
- `hl-bench idle 600` 每秒采样一次，`observe PID 600` 可对已隔离的旧版进程树只读采样。CPU 以逻辑核数归一化，子进程数量变化的区间标缺失。审查发现进程短暂退出会令快照失败，当前中止并返回错误，不能补零。尚缺 GPU 与磁盘计量。自身进程采样测试和 Clippy 通过。
- 已找到 5.2.1 发布构建。旧版真实启动会调用 setLoginItemSettings，E2E 又会跳过托盘，尚无可确认隔离的测试账户，未启动。不得从这些数据推断等功能降幅。

## A-02 GPUI 输入与列表

- 已实现搜索框、组合态保护、可变高虚拟列表、布局开关、Tab 和 Shift+Tab。输入组件由 GPUI 0.3.0 的 Apache-2.0 示例改写并附许可。
- 搜索、版本测试通过。副屏 release 实窗由 ui-probe 限定 PID 和矩形，PrintWindow 核对 10,000 行，发送 WM_CHAR 中文后显示 2,500 行。首次发现行宽随文字变化，修复后复查通过。两次窗口可见探测 214、545 ms，仅为小样本。
- 未验收拼音候选、跨段选择、读屏、滚动掉帧和同进程对照。下一步原生选区、贴图与安全粘贴。

## A-03 副屏原生截图

- 宿主按需抓取副屏 DIB，支持框选、画笔、输入文字、回车原位贴图、拖动、右键穿透及 Ctrl+Shift+F10 恢复，前台 Ctrl+C 发布位图。按 Esc 关闭。注册热键需显式启用。
- 反向越界框选单测、Clippy 通过。release --surface-smoke 在副屏检查笔画像素、中文缓冲、500×250 原位贴图与销毁。一次采集至 UpdateWindow 为 43.324 ms，未测真实输入到呈现。底图不落盘。
- 审查发现 A-01 集成测试会与长测共用锁，已分离生命周期测试互斥并按 PID 查找窗口。原超时场景在长测同时运行时复测通过。
- 未验收真实 F1、中文候选、穿透下层点击、复制回读、负坐标跨屏和 HDR。当前只能同时打开一张贴图。

## A-04 受控文本投递与并行 OCR

- 新增 paste-lab，双目标、列表、非激活示例浮条、一次性投递，校验目标、修订和剪贴板序号。避免读写桌面剪贴板。审查后把浮条改为自有窗口类，票据改为调用方持有，防止重复使用。
- 单测与 Clippy 通过。副屏 --smoke 使用 Edit 控件 EM_REPLACESEL 回读 100/100，拦截目标切换和重复请求各 100 次，显示时前台未变。自动路径没有点击列表、恢复焦点或发送系统粘贴键，不能算实际剪贴板验收。
- 同次启动 Windows OCR 线程。普通字体 012345 识别正确，七段数码字样本误读为「目 记 彐 H5」。未验证旧模型、图像和文件粘贴、真实选词钩子、权限变化或 OCR 繁忙期的持续延迟。

## A-01 空闲采样补记

- [600 秒原始样本](benchmarks/native-idle.csv) 601 点。首次、30 秒、5 分钟、10 分钟的私有提交量分别为 1.91、1.82、1.88、1.88 MiB。初始与末尾 CPU ticks 均 156250，差分低于可测分辨率。进程 1，句柄 156。期间有编译和短测，此数据只代表早期纯托盘宿主。

## A-05 受控窗口录制

- 新增 Rust 原生动态时间码窗，PrintWindow 采帧、FFmpeg VP8/Opus、合成脉冲、暂停和强制中断后另存修复。仅录制自有测试窗。时钟单测及 Clippy 通过。
- 640×360、15 fps 短测首次 4.328 秒，审查后限制音轨终点，复测 4.008 秒，60 帧、10 次暂停、0 帧晚于一个帧周期。7 秒中断保留原件，修复副本 5.999 秒并完整解码，尾部约 1 秒未恢复。10 分钟测试进行中。
- 未验收 WASAPI、真实屏幕录制、交互式回放和 1080p60 长测。该合成源的同步不能等同于真实设备同步。

## A-05 解码复核

- 新增 --replay 副屏静音回放和 --sync 合成轨首尾抽查。审查限定输入为本仓库测试录制路径，单帧解码；原录制程序占用 exe 时用隔离 target-dir 构建。
- 脉冲检测与时钟测试、Clippy 通过。4.008 秒短片在副屏回放 60 帧，第 0、3 秒检测到白块和音脉冲，按解码段起点均为 0 ms 差值。该检查未覆盖物理输出设备。

## A-02 进程组织对照

- 支持独立 GPUI 子进程与 --embedded 同进程延迟建窗。单进程用容量 1 的通道发送开窗通知。退出先请求关闭自有窗口，超时只回收本次创建的无持久编辑样机。宿主无 GPUI 依赖。
- 首测同进程关最后一窗会退出，已设显式退出模式。之后发现控制台进程混入统计，改用 Windows 子系统后版本查询测试、Clippy 和工作区测试通过。
- [副屏交替实测](benchmarks/layouts.csv) 30 轮，120 次可见窗口检查。独立模式首开 p95 279.771 ms，二开 282.543 ms，二次关窗后 600 ms 私有提交量中位 1.96 MiB。同进程分别 230.838 ms、14.269 ms、91.96 MiB。暂选独立方案，关窗即释放仅为本轮对照条件，60 秒留存策略待测。录制和部分编译与本次测试重叠，结果需独占复测。

## A-05 WASAPI

- audio-probe 两秒共享模式探测只取帧数、标记和设备时钟，释放每包，不解引用样本指针。默认不打开设备。编译和 Clippy 通过。
- 独立试音实机双路可打开。系统回环 48 kHz 8 声道 97,440 帧，全有静音标志；麦克风 48 kHz 单声道 94,560 帧，无静音标志。两路各有 1 个不连续标志，未确认原因。未验收声音可听、混音、漂移及权限拒绝。

## A-01 旧版对照准备

- 已按 5.2.1 源码建立默认、仅托盘按需、预热、剪贴板加划词、负载后回托盘及最小宿主六个配置。legacy-fixtures 只生成临时场景目录和定位文件，不启动 Electron。生成器测试检查目录、版本配置和防覆盖，Clippy 通过。
- 仅托盘组保留默认划词，最小宿主组另列。正式启动、设置归一化后实际开关及负载操作还需在隔离环境复核，不计为旧版跑分。

## A-03 截图循环复测

- [100 轮副屏数据](benchmarks/surface.csv) 逐轮检查框选、画笔像素、中文缓冲、贴图原点和尺寸、销毁。静默冒烟模式不获取鼠标捕获。100 轮均通过，采集到 UpdateWindow 返回 p50 20.994 ms，p95 24.575 ms，最大 45.394 ms。回收后 GDI 计数返回 0，USER 为 1。未检验真实输入至显示时延、10 分钟回收增量或 8 小时长稳。

## A-04 系统剪贴板阻塞

- 新增独立 clipboard-probe。仅允许向本次新建并核验名称的非交互窗口站发布合成文本。该站创建失败时直接退出，禁止使用交互桌面兜底。此探针与普通 paste-lab 分开。
- 编译和 Clippy 通过。本机 CreateWindowStationW 返回拒绝访问（错误 5），未进入写入或 WM_PASTE 步骤。未改桌面剪贴板。下一次在支持隔离窗口站的测试环境复测。

## A-02 延迟回收复测

- 增加 --warm 独立进程实验。宿主在线程外通过有界通道和子进程继承的单向管道发送固定唤醒信号，不传业务数据。仅用于样机，正式 IPC 版本和身份协商未实现。默认仍为关窗退出。
- hl-bench warm 实机通过一次，首开 257.554 ms，二开 10.626 ms，二次关窗后 600 ms 合计 98,488,320 字节，等待 61 秒后仅剩宿主 2,007,040 字节。多轮时延和关闭边界竞态待测。审查后确认宿主退出会先断开唤醒写端。

## 第二轮 A-04 · 2026-12-16

按 [CreateWindowStationW 说明](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-createwindowstationw) 在显式名称被拒绝时改用系统名称。两次都坚持仅新建，校验名称、句柄和非交互标志。共享站拒绝测试与 Clippy 通过。实机先报 5，再报 183，系统分配的名称已存在，未执行 WM_PASTE。未发现 Windows Sandbox 或现成隔离运行入口。私有窗口站不能隔离当前账户自启动，故旧版也未启动。

## 第二轮 A-03 · 多贴图

- 每个窗口独立持有裁剪后的 DIB，贴图完成即释放全屏底图。自动模式不捕获主屏鼠标。加入 --pin-lab、--surface-recovery，原点和画笔断言按裁剪后坐标检查。
- 宿主测试与严格 Clippy 通过。实机副屏同时打开 10 张不同标注的 500×250 贴图，像素总计 5,000,000 字节。进程 Private Bytes 由 1,265,664 变为 7,249,920，关闭后 2,203,648。5 秒静止期间新增 WM_PAINT 为 0。
- 首次下层 STATIC 未被命中，诊断显示穿透后已离开贴图。增加 HTTRANSPARENT 并改用可命中的 BUTTON 后，WindowFromPoint 从贴图切换到受控按钮，发送恢复消息后回到贴图。没有移动系统鼠标或注入全局按键，外部窗口真实点击与滚轮待测。

## 第二轮 A-02 · 列表绘制

- 用 cargo build --locked --release -p highlighter-native --features frame-probe 构建，运行 highlighter-native.exe --secondary --frame-probe，另加 --uncapped-probe 仅关闭本次实验的后台限帧。正常构建不启用探针。功能测试、版本测试和严格 Clippy 通过。
- [原始数据](benchmarks/frames)中每组 3 轮，每轮预热 20 帧后滚动 120 次，每次 72 逻辑像素，1 万条可变高数据。step 为序号、顶部行、回调间隔微秒。draw 等为样本数、p50、p95、最大纳秒。refresh 依次为报告刷新周期、按时、迟到、无法测量、错过刷新计数。
- 默认未激活窗口绘制 p95 每轮 0.344、0.366、0.313 ms，回调 p95 37.821 ms，最大 38.931 ms。单独取消非活动限帧的诊断组绘制 p95 0.287、0.302、0.296 ms，回调 p95 6.897 ms，最大 7.683 ms。两组各 360 帧，GPUI 报告 6.944444 ms 周期，未报超预算帧。代码审查确认 GPUI 只在活动窗口统计连续呈现，present_interval 样本为 0，不能把后台绘制数据当成 60/120 Hz 前台实测或实际显示零掉帧。

## 第二轮 A-03 · 回收

[原始记录](benchmarks/surface-recovery.txt)覆盖副屏预热 5 次、正式 100 次、全部销毁后等待 600 秒。每轮检查画笔、文字缓冲、位置和像素。采集到 UpdateWindow 的 p50 / p95 / 最大值为 19.242 / 23.142 / 24.018 ms，贴图为 2.823 / 3.454 / 4.379 ms。每轮销毁后 GDI 计数均为 0，USER 均为 1。Private Bytes 从 2,191,360 到 2,088,960 字节，增量 −102,400 字节，满足本次纯宿主 ≤20 MiB 的数值目标。样本在穿透命中测试补丁前启动。未启用业务模型和划词，不外推至完整配置、真实按键到呈现和 8 小时长稳。

## 第二轮 A-02 · 编辑、选择和可访问性

- 新增 12–22 字号草稿、范围错误、应用和取消后焦点恢复。列表支持 Shift 点击、Shift + ↑↓ 连选整行消息，Ctrl+C 按段拼接。搜索条件变化时清除旧选区。审查后去掉逐行构建时对父实体的可变借用，并校验被点击行仍在当前结果中。
- 3 项单测、版本测试及全特性严格 Clippy 通过。启用 input-probe 特性后副屏运行 --input-probe，24 个检查通过，覆盖组合态保留列表、提交中文、Tab 双向导航、空格、Enter、Esc、错误与有效提交、选择伸缩和取消按钮。ui-probe 实窗 221 ms 可见，图片核对筛选结果为 2,500 条。
- 通过 Windows UI Automation 按自有窗口句柄与进程号定位，读取 Edit、List、ListItem、TogglePattern，开关 Off → On，调用 InvokePattern 后读到正文字号、应用和取消。未启动读屏软件，没有操作系统输入法候选或写入用户剪贴板。任意字符边界跨段拖选仍待补。

## 第二轮 A-05 · WGC 窗口与副屏区域

- 增加 --wgc-window、--wgc-region 与 --wgc-ten-minutes。Windows.Graphics.Capture 两帧池，D3D11 按物理像素裁剪到自有副屏图卡，禁捕鼠标。与本帧 PrintWindow 参考图逐像素核对 RGB，丢弃行填充并重写 alpha，不符则拒绝，2 秒超时失败。没有窗口到屏幕的自动回退。区域模式会让 WGC 在显存接收副屏，只有匹配的 640×360 图卡交给 FFmpeg。合成音轨，15 fps。
- 首轮区域模式将取帧延迟到消费者唤醒，暂停后旧帧有积压，晚到超过 66.67 ms 的有 29/60，p95 为 82.174 ms。审查后改为到帧回调立即取帧，单槽覆盖待处理帧。补 24 位动态图码和解码逐帧顺序校验。严格 Clippy 和录制模块 4 项单测通过。
- [采样记录](benchmarks/wgc)的 source_us 是 WGC 源时间相对首帧的差值，pause_us 为累计暂停，ready_late_us 是相对帧计划时间的就绪滞后，包含参考图、等帧、映射、逐像素验证。修复后三轮交替短测窗口 p95 为 17.520 / 20.038 / 19.460 ms，区域为 19.826 / 19.119 / 19.718 ms。各录 4.008 秒、暂停 10 次，360 个解码帧号顺序正确，超过一帧周期的晚到数为 0。窗口读取后拒绝了 0 / 2 / 0 个候选帧，区域为 32 / 34 / 51 个，含预热，不含单槽被覆盖的帧。合成音轨首尾段内偏差为 0 ms。不能据此判断自由运行屏幕源缺帧率、真实系统音或麦克风同步。

## 第二轮 A-01 · 进程树资源

- hl-bench observe PID SECONDS [.tmp-目录] 读取 PDH GPU Process Memory 和 GPU Engine，按进程树匹配，同一适配器同一引擎累加后取最大。专用和共享显存分列，不加入 Private Bytes。仅显式指定的仓库相对 .tmp- 目录统计普通文件逻辑长度，拒绝重解析点与越界路径。未指定、无实例、无有效计数时保留 NaN。树内任一 PID 或创建时间变动时 CPU 和引擎差分缺测，根 PID 被复用则中止。
- 审查修复 PDH 首次区间无效导致两列有效显存一并丢失的问题。4 项测试和严格 Clippy 通过。实测 [WGC 录制中 60 秒](benchmarks/wgc/usage.csv) 共 61 点，4 个进程，Private Bytes 峰值 293,294,080，CPU 60 个区间平均 0.355%，专用与共享 GPU 分别 15,052,800 / 1,839,104 字节，最忙引擎平均 0.141%，临时文件从 2,493,395 到 3,591,633 字节。首行 CPU 和引擎无基准，保留 NaN。开发和编译同期进行，仅验证计数链路，未用于同机性能差值。

## 第二轮 A-04 · OCR 请求重叠

- 新增 paste-lab --overlap。两个受控原生 Edit 交替接收文本，另一框保留哨兵内容，检查重复、旧序列号、用户修改后旧票据和目标变化四种拒绝路径。仅查询桌面剪贴板序列号，序列变化用旧值模拟。投递与回读后查询该次 Windows OCR 异步请求的状态。
- [三轮原始记录与修复复测](benchmarks/ocr)中，先发识别请求只有 73 / 100 / 97 次回读时仍为 Started。审查后改为目标准备完毕再通知识别线程，单槽通道有界等待。复测 3×100 次均在投递回读后仍有对应请求未完成，普通字体 OCR、目标与哨兵均正确，300 次各类过期请求分别被拒，未检测到前台切换。两项测试、严格 Clippy 通过。
- EM_REPLACESEL 至回读含重复检查，三轮 p95 为 0.256 / 0.246 / 0.236 ms。七段数字仍误识别。同期运行 WGC，仅作并发验证。Started 证明异步请求在途，未精确定位推理线程运行时间。真实 WM_PASTE、权限差异、外部应用输入及用户新复制保护未验收。

## 第二轮 A-03 · 原生划词浮条

- paste-lab --selection 复用非激活原生浮条。在两个自有输入框的鼠标抬起或键盘松开后读取 EM_GETSEL，以 EM_POSFROMCHAR 和实际窗口矩形定位并限制到副屏。仅处理前 4,096 个 UTF-16 码元内的完整选区，点击前核对文本、起止、目标、序列号、修改次数、前台和焦点。审查后增加编辑、失焦或失活时取消与隐藏。
- 加 --smoke 运行自动化，受控 Edit 选取中间的中文与表情。实机 [首轮](benchmarks/selection-1.csv)、[第二轮](benchmarks/selection-2.csv)、[第三轮](benchmarks/selection-3.csv) 各 100 次，检查显示位置、前台、选区不变、仅移动选区时旧操作被拒、模拟失焦时隐藏并取消、替换一次且保留两侧字符。取选区至 UpdateWindow 的 p95 为 2.011 / 2.178 / 2.306 ms。两项单测及 Clippy 通过。同期有窗口录制，未计实际呈现，未注入真实鼠标或读取外部选区，自动化替换不要求激活前台。

## 第二轮 A-02 · 保温策略

- 增加 hl-bench warm-cycles，实机按 33 / 33 / 34 热重开三轮，检查每次宿主返回同一轮子 PID、窗口完全在副屏、关窗 600 ms 后窗口消失且子进程仍在。最后等待 61 秒，确认只剩宿主 2,027,520 字节。严格 Clippy 通过。
- [原始数据](benchmarks/warm-reopen.csv)中三次首开可见耗时 304.000 / 220.104 / 210.020 ms，100 次热重开可见耗时 p50 / p95 / 最大为 10.649 / 13.978 / 26.598 ms，失败和超时均为 0。同期运行受控录制和若干副屏实验，未测实际可输入时刻。
- 三轮首开关窗后进程树约 79 MB，末次关窗 600 ms 后为 101,289,984 / 100,761,600 / 106,921,984 字节。前 5 次上升较快，后续波动，第三轮约第 20 次又有台阶。尚无证据区分驱动缓存与引用未释放。维持关窗即退默认，保温作为实验。精准到期竞态、长期增长、显存与对象归属仍待验证。

## 第二轮 A-01 · 8 小时托盘长测已启动，尚未验收

- hl-bench soak 使用独立互斥名和无热键托盘进程，前后探测真实菜单构造，1 秒一个样本。工作目录下新建独立 CSV 与状态文件。采样时钟偏移超过 1 秒直接报错，避免休眠后突发补样。进程使用 Windows 作业对象，采样器异常退出时清理宿主。
- soak-smoke 实机 3 秒共 4 个采样点，正常退出。另一次与普通 idle 并行，主动结束本次短测采样器后，其宿主也退出。全工作区格式、全特性严格 Clippy、16 项测试、debug 和 release 编译通过。
- 2026-12-16 11:54:25 +08:00 从隔离分发副本启动正式长测，目标结束时间 19:54:25。证据在本机 dist/stage-a2-evidence/tray/tray-1797393265.csv 和同名 .txt。接续先检查状态，禁止把 ready 计作通过。须有 samples_complete=28801、正常退出且无时钟中断，再核对私有提交、工作集、句柄和线程趋势。只验证纯托盘，不含划词或模型。

## 第二轮 A-05 和 A-06 · 分发与结论

- 新的 [WGC 10 分钟样本](benchmarks/wgc/window-600s.csv)为自有副屏窗口、640×360、15 fps，录制期间有其他验证与编译。容器 600.008 秒、合成音轨、10 次暂停，解码编号连续 9,000 帧，就绪滞后 p95 19.470 ms，最大 44.893 ms。另用副屏回放区域样本 60 帧。7 秒强停样本修复副本仍为 5.999 秒。
- 本地 dist/Highlighter-Native-0.1.0-stage-a2-win-x64 目录已抽测版本、30 次启动、100 次菜单、中文输入与首尾合成音画同步。数据和结论见[第二轮报告](benchmarks/stage-a-round2.md)。原始录像保存在 dist/stage-a2-evidence。托盘长测状态同上，未验收。暂保留 GPUI 0.3.0、原生特殊窗口及独立进程关窗即退。保持阶段 A。

## 第三轮 A-05 · 1080p60 采集和解码

- 新增 motion-lab。从 WGC 共用模块读取自有无激活测试窗口，检查 HWND 进程与副屏范围。纵向 1080×1920 动态图卡按独立单调时钟刷新，编码前转置为 1920×1080，不缩放。每帧含 24 位序号和校验字节。按编号填充缺帧的时间槽，解码后重复编号计入缺帧数。预热 1 秒单列，使用 FFmpeg AV1 NVENC 和合成 Opus。
- [实测原始帧号、时间和结果](benchmarks/motion)。首次 10 秒缺 69/600 帧，WGC 源时间经常相差 18.75 ms，写管道中位数 1.065 ms。60 fps 请求 4 ms 最小更新间隔后复测 600 帧未缺失，加入音画检验再录三轮，1,800 帧解码连续，首尾合成音画差值均为 +1.062 ms。未代表实机双路声音。帧码单测和严格 Clippy 通过。
- 12:44:00 +08:00 启动独立 30 分钟验证，证据目录 dist/stage-a3-evidence/motion-1852。以最终解码和首尾检查为准，采集中不得宣称通过。同期有 8 小时托盘长测和开发工作，不能作独占条件下的对照数据。未做两小时演练。

## 第三轮 A-05 · WASAPI 双路时钟与混音

- audio-probe --mix-volatile 显式试音 2 秒，WASAPI 共享模式协商为 48 kHz 双声道 PCM16。在内存中对齐回环和麦克风，混音并丢弃，不播放、不保存音频。每轨容量限制为 3 秒。原有两个模式仍只读取包信息。3 项自动化用合成样本验证增益、静音组合、声道、限幅、乱序、时间戳抖动、设备跳变与边界，严格 Clippy 通过。
- 首次直接按每包 QPC 拼接导致回环 48 帧空隙、46 帧重叠，麦克风各 99 帧。改用首包 QPC 对齐，两路各自按设备采样位置连续拼接，并记录 QPC 偏差。三次各 2 秒实机共同覆盖 95,040 / 94,560 / 94,560 帧，麦克风起点分别晚 2,163 / 2,161 / 2,210 帧，未出现空隙、重叠和无效时间戳。最大时钟偏差为 1,920.6 微秒。各路每轮仍各有一次不连续标记，系统回环包全带静音标志。仍需实机有声源、设备切换、长时漂移补偿与同步回放。

## 第三轮 A-02 · 屏幕计时

- 新增 present-probe --series。用自有窗口 PrintWindow 提取筛选前后消息数的小块像素参照，变化不足时拒测。每次 DwmFlush 后检查副屏位置、窗口 PID 和遮挡，取屏幕小块内存比较。仅向本次启动的 HWND 投递中文 WM_CHAR 与退格消息，不注入全局键盘操作，不保存画面。每轮 10 次冷进程，分别 33 / 33 / 34 次热操作。失败记入输出，连续批量失败中止并报告不完整。
- [第二轮已分发 UI 基线](benchmarks/present-round2.csv)的首屏可见 p50 / p95 / 最大为 469.802 / 482.262 / 500.715 ms，启动至筛选结果可见为 482.160 / 494.311 / 512.008 ms。100 次热变化为 37.172 / 38.112 / 38.767 ms。30 次启动、100 次热操作均无失败、无超时。严格 Clippy 通过。时钟从探针启动或投递消息开始，终点是实际消息数像素匹配，不能证明整段输入、点击与全部内容均已呈现，也没有高速录像和 ETW。同期有 1080p60 录制。

## 第三轮 A-03 / A-04 · 跨进程 UI Automation

- paste-lab --uia 按 33、33、34 次分别新建自有独立进程和副屏 Edit，通过 IUIAutomation2 读取跨进程选区。仅允许子进程 PID，读取前拒绝密码标记和样式，最多 4,096 个 UTF-16 码元。UIA 连接、事务、控制消息设 500 ms 超时。子窗口有 45 秒兜底退出。宿主回复前比较编辑框、选区、文本、版本和剪贴板序列号。审查后补了显示前移动选区和错目标请求的拒绝及清除。
- [三轮共 100 次](benchmarks/uia-selection.csv)在真实副屏通过。取到中间中文和表情、浮条未激活子进程，受控替换后保留两侧字符，重复、选区变更、目标错误、折叠选区和关闭目标均被拒绝。UIA 取词 / 显示到 DwmFlush / 请求及回执 p95 依次 1.657 / 8.765 / 1.290 ms。自动化向实验窗口发固定控制消息，实际编辑由目标内 EM_REPLACESEL 完成，未接管系统剪贴板。未证明外部应用权限、真实键鼠和 WM_PASTE 路径。单测、Clippy 与 release 通过。

## 第三轮 A-05 · 受控视频和四种音轨组合

- 将 640×360 自有图卡提取为共享模块。audio-probe --av-fixture 连续 30 帧 WGC 与 10 次暂停，核对闪光、静音画面和两个频率的合成信号。按同一暂停表删除两条音轨中的暂停区间，分别封装无声、仅系统、仅麦克风、混音四种 WebM。三次合成回归通过，三种含音轨输出每次解码 96,000 个立体声采样帧，保留脱敏样本 dist/stage-a3-evidence/fixture-audio。7 项自动化通过。首次运行视频采集完成后进程曾以 0xc0000005 退出，延长 WinRT 生命周期后未复现，尚未确定首因。
- --av-volatile 使用真实 WASAPI 共享模式，在内存对齐、用本机 FFmpeg 管道封装和解码，不把声音写入文件，不播放环境声音。仅无声测试图卡落入临时目录。首次设备试验拒绝回环远离 QPC 的异常时间戳。静音包允许用 IAudioClock 和队列帧数估算起点，之后检查时钟连续性。偏离过大的非静音包直接失败。
- [修正后一次实机记录](benchmarks/volatile-audio.txt)中 249 个回环包均静音且使用估算时钟，麦克风未校正。10 次暂停共 304 ms。3 种含声路径各 96,000 帧，只有合成样本做频率正确性检查。真实双路有声、输出设备回放、设备切换、长时漂移及物理同步仍待验收。

## 第三轮 A-02 / A-03 · 截图贴图与 GPUI 共存

- present-probe --surface-series 只投递给自有的宿主、截图窗和 GPUI。宿主限制了 WM_HOTKEY 编号、虚拟键和注册状态，布局探针专用例外不注册 F1、不激活、不抓取鼠标。每轮验证筛选数字区域的背景像素、无移动的第一笔、输入中文后的标注底色、贴图位置、销毁和关窗后另一组搜索结果的屏幕像素。每次结束抽查前台 PID。未实际按键、穿透、发布剪贴板、对整幅截图作比对或连续监视前台。
- [首批 100 轮](benchmarks/flow-round3-first.csv)后收紧边界检查，[复跑 33+33+34 轮](benchmarks/flow-round3.csv)也全部通过。消息至截图 p50 / p95 / 最大为 37.578 / 38.430 / 55.554 ms，回车至贴图为 29.216 / 31.350 / 31.888 ms，关闭至新结果为 12.182 / 13.244 / 14.184 ms。宿主与采样工具共 11 项测试通过，严格 Clippy 通过。
- 同期 [GPUI 三轮复测](benchmarks/present-round3.csv)冷进程首屏 474.993 / 490.827 / 514.918 ms，至筛选结果 487.196 / 503.589 / 526.962 ms，热筛选或清空 37.150 / 38.219 / 38.590 ms。30 次冷启动、100 次热操作无失败、无超时。第三轮开发中间构建，测量期间持续长录，不能视作独立空载基线。

## 第三轮 A-05 · 录制审查与复核

- [逐帧复核](benchmarks/motion-audit-2026-12-16.md)加入双运动条、完整 PCM 采样、逐包 PTS 和日志终态。两项首尾检查检不出的故障已通过受损副本验证可拦截。录制流写阻塞看门狗不再依赖日志写入成功。
- 关闭 WGC 前拦截迟到回调，等待在途回调退出并释放暂存引用，最后再释放所属线程 WinRT。4 次自有窗口各 60 帧和 3 次 --av-fixture 各 30 帧均正常退出，每次 10 次暂停。未再出现访问冲突，缺原始栈证据，继续保留风险。

## 第三轮 A-05 · 整屏 WGC 采集

- hl-recorder --wgc-display 只在副屏新建不激活的全屏图卡，验证进程、窗口范围、显示器尺寸和纹理行距。按物理像素逐行与自绘参考图比较 RGB，全部匹配才送入编码器，去除透明通道与行尾填充。尺寸上限 8,294,400 像素，任一边为奇数直接停止。自动化加入右下角一个通道改变即拒绝的测试。录制与长录二进制共 18 项测试、严格 Clippy、release 构建通过。
- 1440×2560、15 fps、自有图卡 VP8 + 合成 Opus 各 4.008 秒。[第一轮](benchmarks/wgc/display-1.csv)、[第二轮](benchmarks/wgc/display-2.csv)、[第三轮](benchmarks/wgc/display-3.csv)每轮各 60 帧解码编号正确，10 次暂停，0 迟帧、0 被拒绝。就绪滞后 p95 为 20.988 / 21.537 / 21.412 ms。复跑区域和窗口各 60 帧都正确、0 迟帧，分别拒绝 62 / 1 张候选帧。保留 dist/stage-a3-evidence/display-1440x2560.webm，SHA256 为 A1EDA91A327AF9DB560505A8DD8DA98CAC1E95EBC7F1212E3632772123B2455B。受控时钟，不代替 4K 或独立时钟动态录制。

## 第三轮 · 汇总回归

- 工作区 cargo fmt、全特性全目标 Clippy -D warnings、debug / release 编译和默认特性 64 项测试通过。首次格式检查发现 UIA 入口不合规，格式化后重跑全部检查。详见 [README](../README.md)。
- 125% 副屏 3 次 12 步 IME 定位与 11 次绘制前查询一致，原输入 24 步及正文 60 步回归通过。保温重开 100 次 p95 14.259 ms，528 次边界请求无超时。关闭 61 秒回收为纯宿主，保温内存增加原因仍在查。
- 控制样本 WM_PASTE 900 次及拒绝旧目标、重复投递、目标关闭和新复制保护通过。真实窗口站仍不可创建，不降级至用户剪贴板。固定数字 30 冷 / 100 热均正确，七段字体 54 次全失败。
- 录制暂停裁剪由理论帧号改为实测 QPC 区间。最终版本 3 次副屏 --av-fixture，逐个复核封装文件，三路合成音轨首尾最大偏差 0.062 / 25.000 ms。真实双路版本只在修正前试过，未计同步通过。

## 第三轮 A-05 · 1080p60 半小时与帧率分档

- [完整日志及独立审计](benchmarks/motion/long-30m.txt)、[逐分钟计数](benchmarks/motion/long-30m.csv)。12:44:00 开始，采集恰好 1,800,000 ms，首秒预热单列。108,000 槽中绘制线程漏 29，另有 63 张未收到，合计 92 个缺槽，0.08519%，连续最多 2 个。合成音画首尾均 +1.062 ms，整段逐帧复核通过。同期有编译及交互测试。该样本达到建议阈值，不能代替 2 小时与真实设备。
- [帧率实验](benchmarks/motion)每档 10 秒，5 / 16 / 24 / 30 / 60 fps NVENC 及 60 fps libvpx 各一次全部补齐。5 fps 首次审计误把可被 5 整除的预热编号当成闪光，保留失败记录。绘制和检查均显式排除预热编号，新增断言，重跑成功。

## 第三轮 A-05 · 两小时录制启动失败与修正

- 13:15:37 启动的首次两小时测试在第 530 张已写帧后断管。FFmpeg 音频路径报 -28，卷可用空间仍超过 900 GB。[原始进程树记录](benchmarks/motion/unpaced-usage.csv)显示前 7 秒私有提交由 736,710,656 升至 1,397,788,672 字节。8 秒以后的零线程记录属退出残留，不计性能。未证明是物理磁盘已满。
- 对无限 lavfi 源限制读取速度为实时、初始预读 1.25 秒，并指定输入时长。运行中的旧程序锁定输出 exe，先取本次 Cargo 已生成且确认包含新参数的独立 release 产物，审计结束后工作区重建通过。13:16:39 启动复测，dist/stage-a3-evidence/paced-2h/motion-28436/result.txt，预计 15:16:40 采集结束，之后还须解码。该二进制 SHA256 为 E71B0AC1D82B6B21B8DFB6F9978614BAF8BAAAFCE6E4D77CF86FD411485B729A，两小时尚未验收。
- [重试起始 60 秒](benchmarks/motion/paced-usage.csv)进程树私有提交范围 570,847,232–572,133,376 字节，未再快速增长。使用工作区 release [三轮](benchmarks/motion/paced-1.txt)[短测](benchmarks/motion/paced-2.txt)[复核](benchmarks/motion/paced-3.txt)，缺 0、1、0 槽，合成首尾均 +1.062 ms。采样和短测并行。

## 第三轮 A-01 · 资源采样复核

- 首次两小时失败后，系统仍可查询已退出进程的计数器，原采样器输出了 4 行零线程记录。现检查快照完整性和进程句柄信号状态，剔除创建时间早于复用父 PID 的子进程，零线程与退出状态直接报错。用等待退出但保留句柄的进程回归。工作区 65 项测试、格式、全目标全特性 Clippy、debug 和 release 均通过。
- [重新采样 60 秒](benchmarks/motion/paced-steady.csv)，录制进程树 4 个进程，私有提交峰值 573,968,384 字节、私有工作集峰值 228,225,024 字节、平均 CPU 2.663%、最忙 GPU 引擎均值 2.785%。专用 GPU 内存 303,161,344 字节，共享峰值 127,791,104 字节。运行中的 8 小时纯托盘长测仍为第二轮版本。

## 第三轮 A-01 · 托盘长测完整性

- 新增 hl-bench audit-soak，检查 CSV 行数、时钟、进程、线程、CPU、退出状态和末行完成标志，按 10 分钟输出资源统计，不自动推断长期增长。首次并发冒烟复测因复用长测单实例被拒。拆分冒烟实例名后独立三秒采样与退出复核通过，未重启八小时实例。
- 13:21:50 实测识别长测未完成，为 5,245 / 28,801 行。前 8 组各 600 秒，私有提交峰值不超过 2,064,384 字节，句柄数 153。CPU 时间计数在当前粒度无可见变化。工作区回归 66 项测试和两种编译、格式、严格 Clippy 均通过。

## 第三轮 A-06 · 样机交付

- 独立分发目录 0.1.0 版本查询通过，13 个可执行文件逐一比对 release。最后一轮 [30 次启动、100 次菜单构造](benchmarks/native-host-round3-final.csv)无失败与超时，p95 分别 15.350 和 0.088 ms。完整边界和技术决定见[第三轮报告](benchmarks/stage-a-round3.md)。暂不切换正式版本。

</details>
