# 录屏合成验证记录

本次使用离线合成素材和测试进程。未启动产品、采集屏幕、接入录音设备或执行两小时诊断。

## D3　慢写入与采集互斥锁

基线生产代码为 `932f09b`。先测原路径，再决定是否引入交换缓冲。单独运行以下测试，防止其他并发单测污染测试进程的内存读数。

```powershell
cargo test --locked --offline --release -p highlighter-host --lib recording::frame_probe::slow_pipe_collisions -- --ignored --nocapture --test-threads=1
```

两个线程在每次写入起点同步。采集线程已备好合成 BGRA，写入线程按样本延迟消费上一帧，模拟编码器管道背压。每轮核验首尾序号，发布完成后进入下一轮。基线保留原先的取锁范围、整帧复制和真实鼠标高亮绘制。写入耗时含高亮和注入的休眠，帧龄取捕获时刻到下次写入开始。时间数据为 P50 / P95，单位微秒。缓冲容量按 Vec 实际容量求和，私有占用为各轮完成时 K32GetProcessMemoryInfo 的 PrivateUsage 最大采样值，单位字节。

| 基线场景 | 核验帧数 | 采集等锁 | 写入耗时 | 帧龄 | 帧缓冲容量 | 进程私有采样峰值 |
|---|---:|---:|---:|---:|---:|---:|
| 640×360 无阻塞 | 32 | 0 / 0 | 0 / 0 | 20 / 37 | 1843200 | 4141056 |
| 640×360 每四次阻塞 40 ms | 32 | 0 / 40407 | 0 / 40396 | 26 / 40438 | 1843200 | 4141056 |
| 640×360 每次阻塞 20 ms | 32 | 20314 / 20529 | 20300 / 20525 | 20340 / 20558 | 1843200 | 4141056 |
| 3840×2160 每次阻塞 20 ms | 16 | 20304 / 20454 | 20304 / 20443 | 21505 / 22058 | 66355200 | 70639616 |
| 同上，开启高亮 | 16 | 21702 / 23453 | 21703 / 23432 | 23008 / 24754 | 99532800 | 103886848 |

有意安排写入和采集争用后，等锁时间接近写入耗时。决定尝试两张 CPU 图像缓冲，写入和高亮移到锁外。此测试不含 GPU 映射、设备或真实编码器吞吐，不能推断实机掉帧率。每轮都等发布完成，故帧龄仍包含整轮延迟。

### 交换缓冲后

基线测试见提交 `769bddb`。复测在相同 Release 配置和同步方式下改用生产代码的借用、交还、交换和光圈区域备份。采集等待按两次获取互斥锁的耗时求和，数值向下取整到微秒。表中 0 表示低于 1 微秒。

| 交换后场景 | 核验帧数 | 采集等锁 | 写入耗时 | 帧龄 | 帧缓冲容量 | 进程私有采样峰值 |
|---|---:|---:|---:|---:|---:|---:|
| 640×360 无阻塞 | 32 | 0 / 0 | 0 / 0 | 0 / 11 | 1843200 | 4104192 |
| 640×360 每四次阻塞 40 ms | 32 | 0 / 0 | 0 / 40505 | 7 / 40509 | 1843200 | 4104192 |
| 640×360 每次阻塞 20 ms | 32 | 0 / 0 | 20427 / 20532 | 20439 / 20536 | 1843200 | 4104192 |
| 3840×2160 每次阻塞 20 ms | 16 | 0 / 0 | 20494 / 20536 | 20499 / 20548 | 66355200 | 70598656 |
| 同上，开启高亮 | 16 | 0 / 0 | 20467 / 20530 | 20477 / 20542 | 66363300 | 69677056 |

采集侧不再等待管道，写入仍受实际编码速度约束。4K 样本开启高亮时，额外备份面积为 45×45，8,100 字节，最大小数坐标按 46×46 预留。未开启高亮仍保持两张图像的容量。另用无设备单测覆盖多帧覆盖、静态复用、写入失败后清除光圈、暂停期间样本、停止、窗口错误及落后超过两秒的保护。

## 录屏功能回归

2026-12-26 在共享工作区验证至 `2cf7284`。使用本机已有 FFmpeg 8.1.1 full build。测试二进制没有启动产品界面，也未打开真实桌面、窗口、播放端点或麦克风。以下命令在仓库根目录执行，临时目录只存本次合成材料。锁等待表使用前面的独立 Release 测量，普通回归中的 Debug 数据不参与对比。

```powershell
$env:TEMP = (New-Item -ItemType Directory -Path '.tmp-recording-1226' -Force).FullName
$env:TMP = $env:TEMP
$env:HIGHLIGHTER_TEST_FFMPEG = (Get-Command ffmpeg.exe).Source
$env:HN_NUMBERED_CLIP = Join-Path $env:TEMP 'numbered.mp4'
& $env:HIGHLIGHTER_TEST_FFMPEG -hide_banner -loglevel error -nostdin -n -f lavfi -i 'testsrc=size=160x90:rate=30:duration=4' -vf "drawtext=fontfile='C\:/Windows/Fonts/arial.ttf':text='%{n}':x=5:y=5:fontsize=18" -c:v libx264 -pix_fmt yuv420p $env:HN_NUMBERED_CLIP
cargo test --locked --offline -p highlighter-host --lib --no-fail-fast -- --include-ignored recording:: surface::record::
cargo test --locked --offline -p highlighter-native --bin highlighter-native --no-fail-fast -- --include-ignored home::recording:: home::search::
cargo test --locked --offline -p platform-win --lib locale::recording::
cargo clippy --locked --offline -p highlighter-host -p highlighter-native -p platform-win --tests --message-format=short
```

| 范围 | 通过 | 其中默认忽略、显式运行 |
|---|---:|---:|
| 宿主录屏、录屏设置、选区录制 | 101 / 101 | 6 项合成媒体和 1 项锁等待 |
| 工作台、剪辑与设置搜索 | 38 / 38 | 1 项编号画面 |
| 三语查找 | 1 / 1 | 0 |

Clippy 退出码为 0。已有代码仍有参数数量、条件合并、切片遍历等提示。上述各组与全库测试范围重叠，不应直接相加。

### A2　故障时的声音片段

- 参考 [OBS 32.0.4 的 WASAPI 断连处理](https://github.com/obsproject/obs-studio/blob/32.0.4/plugins/win-wasapi/win-wasapi.cpp#L1111-L1141)。在 `9703a5f`、`78f62f7` 中分别验证单轨中断和视频首帧失败。采集线程报错后立刻更新该轨状态，控制条每 125 毫秒刷新。模拟断连到内存状态可见的断言低于 1 秒，实际设备报错与控制条绘制延迟待实机测量。
- 用 48 kHz、16 位、单声道 PCM 注入空头、95,999、96,000、960,000 字节、伪造采样率、源文件被替换和同名目标冲突。只在验证身份、格式和完整采样后修复副本。合成样本分别核对 1 秒、10 秒的有效长度，以及原始文件逐字节不变。暂停时应用退出保留麦克风，应用片段不加入视频。
- 编码器首帧写入失败、应用声完整、麦克风达到 WAV 上限、保存位置暂不可用的组合，重试只生成两个独立 WAV。仅有容器头时不发布视频。已有视频的片段重试不重复发布。确认丢弃或准备期取消时不保留录制。
- 可用片段在录制保存目录下的 `PartialAudio`，文件名含 `application`、`system` 或 `mic` 及有效毫秒数。目录冲突或空间不足时先排除障碍，再在「录屏 → 录制恢复 → 重试恢复」处理。受损源文件仍保留在会话目录，空头和不对齐片段不会被当成有效音轨。

### D2　剪辑导出

参考 [ScreenToGif 2.41.1 的 FFmpeg 错误读取](https://github.com/NickeManarin/ScreenToGif/blob/2.41.1/ScreenToGif/Util/EncodingManager.cs#L1704-L1730)。`932f09b` 先确定本次有效音轨，再检查容器、编码器和滤镜。并行读完标准错误，仅保留尾部 8,192 字节。输入超过 1 MiB 的合成错误文本，确认提示不带原文或输入路径。

- 实际执行合成无声 MP4、WebM、GIF 与有声 MP4 导出，使用 440 Hz 和 1,000 Hz 测试音核对单轨、混音、分轨增益及预览解码结果。检查原片字节未变。
- 用模拟能力表验证无声 MP4、WebM 在其他组件齐全时不需要 AAC、Vorbis。有声项目音量设为零仍保留音频编码要求。缺轨确认、缺滤镜、输出已存在、取消和磁盘空间错误分别测试。没有卸载真实编码器或填满本机磁盘。

### D4　可录时长提示

`bdaa33d` 在录制中每 5 秒检查一次。使用 [GetDiskFreeSpaceExW](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-getdiskfreespaceexw) 的当前用户可用容量，并结合 [卷挂载路径](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-getvolumepathnamew) 和 [卷名称](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-getvolumenameforvolumemountpointw) 区分录制盘与分轨盘。以实际视频增长和 WAV 头部速率估算，预留合并暂存、保留分轨和受损片段副本。

合成采样验证同卷、异卷、余量突降及恢复、目标目录不可用、未知增长、暂停和停止。控制条显示先到的录制盘、分轨盘或 WAV 时长上限，剩余不超过 5 分钟时提示。估算不触发停止。另用边界算术验证每次写入前检查 RIFF 容量，达到上限只停止受影响音轨。没有创建 4 GiB 测试文件。

### E2　仅录目标应用声音

「录屏 → 窗口录制 → 录制目标」选定窗口，在「声音」中开启「播放声音」和「仅录目标应用声音」。点「开始窗口录制」，核对应用名、PID、窗口和麦克风后选择「确认录制」。搜索「进程录音」会先定位尚未满足的前置选项。控制条点「⋯」后可选「应用声静音」或「恢复应用声」，剪辑面板的分轨标为「应用音轨」。

- 依据 [Microsoft 进程回环示例](https://learn.microsoft.com/en-us/samples/microsoft/windows-classic-samples/applicationloopbackaudio-sample/) 和 [示例代码](https://github.com/microsoft/Windows-classic-samples/blob/main/Samples/ApplicationLoopback/cpp/LoopbackCapture.cpp#L51-L117)，采用包含目标进程树的模式。它可能录入同一进程树中其他窗口、标签页的声音。麦克风另选。普通窗口录制、全屏和选区沿用原有播放声音设置，进程回环不可用时不切换为全系统声音。
- `bd34aed`、`185c10a`、`6ed7864` 验证临时共享内存票据、进程创建时间、窗口句柄、类名、PID 及源设置约束。窗口和全屏工作台请求即使为无声或仅麦克风也要核对。区域录制在单独确认、准备检查和开始前复核。读取损坏的设置不允许自动按新安装处理。通过模拟进程状态验证根进程退出、仍有子进程、复用 PID、失效句柄和音源改变时的拒绝路径。选定应用的窗口标题不会写入票据。
- 依照 [ActivateAudioInterfaceAsync](https://learn.microsoft.com/en-us/windows/win32/api/mmdeviceapi/nf-mmdeviceapi-activateaudiointerfaceasync) 和 [GetActivateResult](https://learn.microsoft.com/en-us/windows/win32/api/mmdeviceapi/nf-mmdeviceapi-iactivateaudiointerfaceasyncoperation-getactivateresult) 的生命周期要求，测试直接构造 COM 回调及其参数并模拟通知，无实际设备激活。曾在回调析构测试触发堆损坏，已改为借用参数内存并仅由 Rust 所有者释放。复测回调晚到、操作失败、激活被拒、结果为空、超时和取消，迟到回调没有打开后续会话的权限。
- `2cf7284` 将音源初始化和启动放到计时前。等待初始化上限 5.5 秒，含应用激活的 5 秒。随后最多等 0.5 秒确认启动，每次等待最多 20 毫秒后检查停止标志。同步测试覆盖晚到、拒绝、停止、无声和多轨同时放行。按 [WASAPI 数据包首帧的 QPC 时间戳](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudiocaptureclient-getbuffer) 拒绝早于录制起点或恢复时刻的包，以及[无法可靠确定时刻的包](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/ne-audioclient-_audclnt_bufferflags)。用延迟 2 秒的合成时间戳验证前置静音受有效录制时长限制。

未覆盖的实机场景包括两个应用同时播放时的实际隔离、设备拒绝与热拔插、窗口或子进程的真实生命周期、声画同步、真实卷和配额变化、控制条在不同 DPI 下的排版。上述源代码测试不构成安装、实机通过或长时间诊断记录。
