# DeepSeek 开发交接 · 截图工具栏「区域录制」

**下一项任务**　用户在普通截图里框好区域，点击工具栏「区域录制」，直接录下该位置后续发生的桌面变化。停止后，能从现有「录屏 → 最近录制」打开 WebM。**全程只框选一次，任何失败都不能扩大录制范围或改录其他屏幕。**

> **接手结果（2026-12-17）**：已按本文在 Highlighter-Native 完成区域录制的源码闭环。本地提交 `b1a7f03`、`1c5aa3e`、`13a8b4b`、`b396a7d`、`186f027`；已推送并纳入 0.9.3 Setup（2026-12-17 23:38 与 2026-12-18 08:55 重制）；23:43–23:58 首轮实机验证核心流程通过，其余待确认。实现、检查与待确认项见 [docs/handoff.md#region-recording-delivery](handoff.md#region-recording-delivery) 和 [docs/progress.md](progress.md)。以下保留原始交接与验收建议。

**完成后继续**　按[后续开发清单](development-roadmap.md)接手 P0-1 窗口录制。
## 可直接发给 DeepSeek

```text
请在 Highlighter-Native 接手开发截图工具栏的「区域录制」。先读 AGENTS.md、docs/handoff.md 开头和 docs/region-recording-handoff.md（仓库里没有就读我附的同名文档）。检查 git status --short --branch 和 git log -8 --oneline，保留已有改动。基线是 origin/main 的 d86c8af，如有更新先读差异。

直接实现从现有截图选区启动，到倒计时、实时区域采集、控制条暂停/继续/停止、保存及最近录制的完整流程。沿用已有全屏录制引擎和声音设置。优先保证选区外像素不进入编码器、首帧没有截图遮罩、启动失败可恢复、原有全屏入口行为不变。按下文建议处理未指定的细节。本地搜索已接入，跳过旧交接中的本地搜索任务。

区域录制源码完成后，按 docs/development-roadmap.md 从 P0-1 窗口录制继续。遵守仓库对测试和交付的约定。按功能小粒度本地提交，不推送。完成后更新交接、进度和操作说明，列出提交、实际执行的检查、未完成项及需要我在 Windows 上确认的行为。
```

## 已同步的代码

[远端基线 d86c8af](https://github.com/SherUnlocked-4869/Highlighter-Native/commit/d86c8af7df730f936d6e4260c0f353b71b19e70d) 包含从 `2da8730` 之后的 17 个提交。程序变更到 `ebaa17c`。旧交接中的「未推送」描述的是当时状态。**区域录制仍待开发**。据[总交接](handoff.md)，最近交付的 20:01 版 0.9.3 Setup 不含本地搜索和录屏。以下均为源码现状，尚无本轮实机结论。

| 已有能力 | 接手时读这里 |
|---|---|
| 截图选区、工具栏与长截图 | [surface.rs](../apps/host/src/surface.rs) 的 `Canvas`、`output`、`dispatch`，以及 [long.rs](../apps/host/src/surface/long.rs) 的 `start`、`open`。长截图已有选区换算、忽略标注确认和主窗隐藏状态转交。 |
| 全屏采集和编码 | [recording.rs](../apps/host/src/recording.rs) 的 `start → run_recording → Slot → FFmpeg`。[wgc.rs](../apps/host/src/recording/wgc.rs) 已用 `CopySubresourceRegion`，当前矩形固定从显示器左上角开始。 |
| 设置、声音和控制 | [录屏偏好](../apps/host/src/settings/recording.rs)、[WASAPI](../apps/host/src/recording/audio.rs)、[工作台](../apps/ui/src/home/recording.rs)、[控制条](../apps/ui/src/recording_bar.rs)、[托盘](../apps/host/src/lib.rs)。共用一个宿主录制会话。 |

## 首版交互建议

用户指定了入口和目标。以下是建议默认值，具体交互如有新反馈以用户为准。

1. 普通桌面截图完成框选或智能选区确认后，在「长截图」旁显示摄像机图标及「区域录制」提示。窄屏沿用换行和「更多」。白板、贴图、历史重编、贴图再标注均禁用。保留工作台和托盘原有全屏开始方式。
2. 点击时锁定**这一刻的选区**，录制固定位置。窗口移走后，录下原位置新出现的内容。存在标注时用 `Editor::marked()` 判断，提示「区域录制将忽略当前标注，是否继续？」。取消则原样返回。尤其要说明马赛克和遮挡不会保护视频里的内容。
3. 沿用已保存的帧率、画质、倒计时（0/3/5 秒）、系统声音和保存目录。默认开启的系统声音来自默认播放设备，可能包含选区外应用的声音。提示用户可在录屏工作台关闭。选区仅本次有效，不写入 `last_display_id`、截图历史、剪贴板或截图自动保存。即使选择「本次不记历史」，停止后仍会保存视频。
4. 进入准备阶段即可停止。录制中共用控制条、托盘和工作台的暂停、继续、停止与计时。成功后更新最近文件。保留 WebM/VP8、可选 Vorbis 和声音失败时的无声回退。跨屏拼接、跟随窗口、独立选区器、麦克风混音及剪辑导出留到后续。

## 推荐开发顺序

### 1. 让现有引擎接受一次性录制目标

保留 `recording::start()` 作为全屏入口。建议增加宿主内部的 `start_region(...)`，两者共用启动、互斥、倒计时、采集、编码及清理。截图与录制都在宿主进程，直接传值即可。保留 [home.rs](../apps/host/src/home.rs) 的命令号、`pack/unpack` 和控制条独立的 `BAR_MESSAGE`。

- 全屏路径保留当前显示器偏好和鼠标屏回退。区域路径显式携带来源显示器设备名、原 `rcMonitor` 和选区矩形。不要让无效选区变成表示全屏的空值。准备、录制、暂停、停止中都拒绝第二次启动，提示「已有录制正在进行」，不得触发托盘的停止切换逻辑。
- [placement.rs](../apps/host/src/surface/placement.rs) 的 `full_display`、`on_display` 可用于检查。普通截图的 `c.screen` 是显示器物理边界，`c.selection` 是相对截图原点的源像素。桌面左上角为两者原点相加。用有符号宽整数检查加法、非空、整块包含及显示器身份，再减去该屏 `rcMonitor` 原点得到 WGC 局部坐标。不要用工作区、工具条 DIP、鼠标当前位置或再次乘 DPI。
- **先检查原始范围，再向内取偶数。** 保留左上角，宽高各向下取偶，任一不足 2 像素则提示重选。倒计时结束、创建 WGC 前重查设备和边界。显示器断开、位置或分辨率变化导致映射失效时中止并提示重新框选。

例如左侧副屏原点为 `(-1920,-120)`，选区为 `(101,51,641,361)`。桌面起点为 `(-1819,-69)`，WGC 源矩形为 `[101,741) × [51,411)`，成片为 **640 × 360**。左上角的奇数偏移保持原值。

### 2. 在 WGC 复制时裁剪

扩展 `Source::start_monitor`。保留显示器大小的 `GraphicsCaptureItem`、帧池和 `item_size`，用 `item.Size()` 核对目标屏尺寸，继续在 `copy_frame` 比对 `ContentSize()`。WGC 仍获取显示器帧，选区之外的像素应在 GPU 上排除。

- 将 `D3D11_BOX` 设为局部 `left=x, top=y, right=x+w, bottom=y+h, front=0, back=1`。右、下界不包含在内。复制到目标纹理的 `(0,0)`，staging 纹理可按输出宽高分配。保留 `RowPitch` 逐行读取，CPU 端从每行起点取 `w*4` 字节，避免重复偏移。
- `Source.width/height`、`output`、`Slot` 首帧、FFmpeg `-video_size` 与后续帧长度均按实际输出尺寸计算，检查 `w*h*4` 溢出。禁止先写整屏视频再裁剪。可只读参考[实验版源矩形](../apps/recorder/src/wgc.rs)，不要带入其固定副屏和测试图限制。
- 留意现有 `next_frame` 将部分关闭情况返回为 `TimedOut`，采集循环会继续等待。区分静态桌面的暂时无新帧与目标关闭，限制首帧等待，错误时唤醒等待方。停止、断屏和退出都应能回收线程及子进程。

### 3. 接通截图动作与窗口交接

在 [editor.rs](../apps/host/src/surface/editor.rs) 增加 `Action::RecordRegion`，同步 [toolbar.rs](../apps/host/src/surface/editor/toolbar.rs) 的 `TOOLS`、`Editor::disabled` 和[图标](../apps/host/src/surface/editor/toolbar/icons.rs)。加入 `surface.rs::output`，让按下、松开、失焦保护生效。在 `dispatch` 参照 `Action::Long` 再检查前台、编辑状态、非贴图、非白板、无 `reedit` 及有效选区。确认框返回后重新核对窗口和选区。

| 时点 | 宿主应做的事 |
|---|---|
| 点击到隐藏前 | 校验选区、录制占用和设置。同步失败沿用截图的状态提示与 `FEEDBACK`，不丢选区。只在短暂借用 `CANVASES` 时取数据，弹窗、隐藏和销毁都放在借用结束后。 |
| 准备和倒计时 | 暂时隐藏截图窗并保留编辑现场，确认已隐藏且桌面完成合成后再允许采帧，0 秒也走同一路径。参考 [mask.rs](../apps/host/src/surface/mask.rs) 和 [home/capture.rs](../apps/host/src/home/capture.rs) 的 `DwmFlush`。防止重复唤起截图把隐藏窗带回前台。 |
| 首帧写入成功 | 由工作线程通知宿主线程，按会话标识核对回调。仿照 `long::open` 转交 `editor.hidden_home` 给宿主保存，再销毁截图窗。该对象析构会恢复主窗，应等本次采集结束后再释放。不要把窗口对象传给采集线程。 |
| 首帧前停止或失败 | 现有 `start()` 返回成功仅代表线程已启动，FFmpeg 查找、WGC 和编码仍可能失败。取消或失败时清理本次临时文件，恢复仍有效的截图及标注。失败时显示具体原因，屏幕已失效则提示重选。忽略旧会话的迟到通知。 |
| 录制结束 | 复用现有保存、音视频合并、清理和 `shutdown`。只在成功时更新 `RecordingLastOutput`。失败保留可见错误，不把临时文件列为成片。 |

控制条当前通过 `home::display` 放置，并尝试 `WDA_EXCLUDEFROMCAPTURE`。建议优先放在选区所在屏的选区外，按实际 DPI 避边。当前控制条先显示再设置排除属性。建议先隐藏定位，检查排除捕获的返回值，确认安全后再显示。无法避开且排除失败时保持隐藏并提示用托盘停止。不要让控制条或截图遮罩进入首帧。

### 4. 收尾与交付判断

更新[截图语言表](../crates/platform-win/src/locale/native.rs)、[录屏语言表](../crates/platform-win/src/locale/recording.rs)和工作台中「区域/窗口录制暂未接入」的说明，覆盖简中、繁中、英文。同步[截图历史提示](../apps/host/src/surface/editor/toolbar/history.rs)、[使用说明](tools-guide.txt)、[总交接](handoff.md)与[开发进度](progress.md)。工作台所选全屏显示器仍是下次全屏偏好，避免将其显示为当前区域来源。

**以下是预期结果，留待用户实机确认。**

| 场景 | 能观察到的结果 |
|---|---|
| 工作台选主屏，在负坐标副屏框选，倒计时中移动鼠标 | 视频始终来自原选区，四边无邻近内容。下一次全屏仍按原设置启动。 |
| 选区内外各有动态内容，选区带马赛克，倒计时为 0 | 拒绝确认时保留标注。接受后只显示区域内真实变化，无标注、截图工具栏或自动恢复的主窗。 |
| 准备时停止、重复点击、缺少 FFmpeg、断屏 | 没有第二个录制会话或意外全屏文件。失败有明确提示，重复点击不打断已有录制，失败不覆盖上次成功路径。 |
| 暂停后继续，分别通过控制条或托盘停止 | 计时排除暂停段，工作台可打开最终 WebM。系统声音遵守开关，音频失败仍有无声成片。 |

遵守 [AGENTS.md](../AGENTS.md)。本交接不新增测试授权，旧文档对特定会话的例外不自动延续。默认不运行测试、CI、探针、应用或实际录屏，不安装、打包或推送。仅在 Native 工作，原版只读。交付报告分开写明源码完成度、实际检查、入包情况和实机待确认项。
