# Highlighter Native

面向 Windows 11 x64 的 Highlighter 桌面应用，使用 Rust 和 GPUI 开发。

**当前进度为 0.1.0 工程初始化。** 已提供独立 Cargo 工作区、最小 GPUI 窗口和版本查询。截图、贴图、划词、剪贴板、OCR、录屏等功能待实现。当前程序不接管快捷键、托盘或旧版用户数据。

[阅读重写方案与分阶段验收标准](docs/rust-rewrite-decision-2026-12-16.md)

## 本地运行

准备 Windows 11 x64、Rustup、Visual Studio 的 C++ 桌面开发工具和 Windows SDK。仓库通过 `rust-toolchain.toml` 选择 Rust 1.100.1 MSVC，`Cargo.lock` 锁定依赖。首次构建会下载工具链和依赖。

```powershell
cargo build --workspace --locked
cargo run --locked -- --version
cargo run --locked -- --secondary
```

`--version` 打印版本后退出，不创建窗口。`--secondary` 将验证窗口放在副屏，找不到副屏时退出。手动在默认显示器运行可使用 `cargo run --locked`。

## 本地检查

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

## 目录

- [apps/ui](apps/ui) 包含 GPUI 入口与版本查询测试。
- [docs](docs) 保存设计决策与验收计划。

从方案第 8 节的关键路径样机开始，按实际需要新增常驻宿主与共享库。原项目的源码和 Git 历史保留在原仓库。
