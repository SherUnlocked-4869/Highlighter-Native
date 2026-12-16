# Highlighter Native

面向 Windows 11 x64 的 Highlighter 桌面应用，使用 Rust 和 GPUI 开发。

**0.1.0 · 阶段 A 技术样机，尚未通过整体验收。** 支持独立托盘、GPUI 消息列表、原生副屏截图贴图，以及受控输入与媒体实验。默认不注册热键，不导入旧版数据，不设置自启动。

[开发进度](docs/progress.md) · [实测报告与待验收项](docs/benchmarks/stage-a.md)

[阅读重写方案与分阶段验收标准](docs/rust-rewrite-decision-2026-12-16.md)

## 本地运行

准备 Windows 11 x64、Rustup、Visual Studio 的 C++ 桌面开发工具和 Windows SDK。仓库通过 `rust-toolchain.toml` 选择 Rust 1.100.1 MSVC，`Cargo.lock` 锁定依赖。首次构建会下载工具链和依赖。

```powershell
cargo build --workspace --locked
cargo run --locked -- --version
cargo run --locked -- --secondary
```

`--version` 输出版本后退出。`--secondary` 将验证窗口放在副屏，找不到副屏时退出。使用 Tab 和 Shift+Tab 切换搜索框与布局按钮，空格切换布局。列表使用 10,000 条合成记录。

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
| `paste-lab.exe --smoke` | 双输入目标及并行 Windows OCR。去掉参数可手动选择目标后双击列表或点击示例浮条 |
| `clipboard-probe.exe` | 独立非交互窗口站的 WM_PASTE 验证。隔离失败直接退出，本机创建被拒绝 |
| `hl-recorder.exe --short` | 录制自有副屏图卡与合成音轨。另有 `--interrupt` 和 `--ten-minutes`，输出位于新建的 `.tmp-record-*/` |
| `hl-recorder.exe --replay <文件>` | 副屏静音回放。用 `--sync <文件> <整秒数>` 核对合成音轨和闪光 |
| `audio-probe.exe --loopback` | WASAPI 两秒包统计。仅 `--loopback-and-mic` 同时打开麦克风，不读取样本内容 |

录制和回放需 PATH 中的 FFmpeg 与 ffprobe，本机验证使用 8.1.1。以上工具只供开发验证。独立性能测量步骤和局限见实测报告。

## 本地检查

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
