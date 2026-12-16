# Highlighter Native

面向 Windows 11 x64 的 Highlighter 桌面应用，使用 Rust 和 GPUI 开发。

**0.1.0 · 阶段 A 技术样机，尚未通过整体验收。** 支持独立托盘、GPUI 消息列表、原生副屏截图贴图，以及受控输入与媒体实验。默认不注册热键，不导入旧版数据，不设置自启动。

[开发进度](docs/progress.md) · [首轮报告](docs/benchmarks/stage-a.md) · [第二轮实测与待验收项](docs/benchmarks/stage-a-round2.md)

[阅读重写方案与分阶段验收标准](docs/rust-rewrite-decision-2026-12-16.md)

## 本地运行

准备 Windows 11 x64、Rustup、Visual Studio 的 C++ 桌面开发工具和 Windows SDK。仓库通过 `rust-toolchain.toml` 选择 Rust 1.100.1 MSVC，`Cargo.lock` 锁定依赖。首次构建会下载工具链和依赖。

```powershell
cargo build --workspace --locked
cargo run --locked -- --version
cargo run --locked -- --secondary
```

`--version` 输出版本后退出。`--secondary` 将验证窗口放在副屏，找不到副屏时退出。使用 Tab 和 Shift+Tab 切换焦点，空格切换布局。字号为 12–22，Enter 保存，Esc 取消。列表使用 10,000 条合成记录，Shift 点击或 Shift + ↑↓ 连选整条消息。主动按 Ctrl+C 会覆盖系统剪贴板。

## 运行阶段 A 样机

从仓库根目录运行。先构建完整工作区，让同目录下的宿主能找到界面程序。关闭已运行的验证宿主后再切换进程模式。

```powershell
cargo build --workspace --release --locked
.\target\release\highlighter-host.exe
```

双击托盘图标打开副屏界面。右键菜单可选副屏截图或退出。`highlighter-host.exe --warm` 让单独的界面进程在关窗后保留 60 秒。`highlighter-native.exe --embedded` 可体验同进程延迟建窗。独立宿主仅在显式传入 `--f1` 时注册 F1，冲突见图标提示。测试环境应避免与旧版同时接管热键。

截图时拖动选区，再拖动画线或输入文字，按回车固定为贴图。左键拖动贴图，右键开启穿透，Ctrl+Shift+F10 恢复。恢复键占用时不开启穿透。前台 Ctrl+C 覆盖系统剪贴板，Esc 关闭。仅在脱敏桌面操作。

### 独立实验

| release 目录程序 | 作用 |
|---|---|
| `ui-probe.exe` | 只向自有副屏窗口投递“中文”，保存临时截图到 `.tmp-ui/` |
| `highlighter-host.exe --surface-smoke` | 副屏框选、标注、贴图、销毁检查。改用 `--surface-stress` 连续执行 100 次 |
| `highlighter-host.exe --surface-recovery` | 预热 5 次、正式 100 次、空闲 600 秒。另用 `--pin-lab` 同屏验证十张贴图和穿透命中 |
| `hl-bench.exe warm-cycles` | 三轮共 100 次热重开，末轮关窗等待 61 秒。用 `observe PID 秒数 [.tmp-目录]` 只读采样已隔离的进程树和指定测试目录 |
| `hl-bench.exe soak` | 独立无热键托盘宿主采样 8 小时，在当前工作目录新建 tray-时间戳.csv 和 .txt。请在独立证据目录运行，`soak-smoke` 缩短为 3 秒，不能计为长稳通过 |
| `paste-lab.exe --smoke` | 双输入目标及并行 Windows OCR。去掉参数可手动选择目标后双击列表或点击示例浮条 |
| `paste-lab.exe --overlap` | 逐次确认受控编辑框回读后 OCR 请求是否仍在途。独立的 `--selection --smoke` 检查划词浮条，省略 --smoke 可在两个测试框中手动选词 |
| `clipboard-probe.exe` | 独立非交互窗口站的 WM_PASTE 验证。隔离失败直接退出，本机创建被拒绝 |
| `hl-recorder.exe --short` | 录制自有副屏图卡与合成音轨。另有 `--interrupt` 和 `--ten-minutes`，输出位于新建的 `.tmp-record-*/` |
| `hl-recorder.exe --wgc-window` | WGC 录制自有窗口 4 秒，`--wgc-ten-minutes` 录制 600 秒。逐帧校验解码后编号，音轨为合成信号 |
| `hl-recorder.exe --wgc-region` | 仅在脱敏副屏运行。WGC 接收整个副屏，在显卡上裁剪图卡区域，画面与图卡逐像素核对后才送入编码器。图卡被挡住可能超时 |
| `hl-recorder.exe --replay <文件>` | 副屏静音回放。用 `--sync <文件> <整秒数>` 核对合成音轨和闪光 |
| `audio-probe.exe --loopback` | WASAPI 两秒包统计。仅 `--loopback-and-mic` 同时打开麦克风，不读取样本内容 |

录制和回放需 PATH 中的 FFmpeg 与 ffprobe，本机验证使用 8.1.1。以上工具只供开发验证。独立性能测量步骤和局限见实测报告。

## 本地检查

界面诊断需另行构建，普通构建不包含探针。运行输入探针时检查输出包含 `passed,checks=24`。帧时探针保持窗口不激活，另加 `--uncapped-probe` 可测关闭非活动窗口限帧的诊断组。

```powershell
cargo build --locked --release -p highlighter-native --features input-probe,frame-probe
.\target\release\highlighter-native.exe --secondary --input-probe | Out-String
.\target\release\highlighter-native.exe --secondary --frame-probe | Out-String
```

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

## 目录

- [apps/host](apps/host)、[apps/ui](apps/ui)、[apps/recorder](apps/recorder) 包含托盘、界面和录制样机。
- [crates/platform-win](crates/platform-win) 提供显示器、版本门槛与宿主探测。
- [tools](tools) 与 [tests/fixtures](tests/fixtures) 提供采样、受控投递和隔离场景。
- [docs](docs) 保存设计决策与验收计划。

原项目的源码和 Git 历史保留在原仓库。
