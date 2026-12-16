# Highlighter Native

Windows 11 x64 桌面应用，使用 Rust、GPUI 和 Win32 重写 Highlighter。

**当前开发版未获用户认可。** 用户报告安装后没有主界面、托盘左键单击无响应、右键菜单跳到副屏、截图工具栏大量缺项、新贴图出现自动穿透。本地源码已针对五项反馈做了修改，截图工具栏仍有缺项。未重新构建或交付，实机待确认。

[新会话交接](docs/handoff.md) · [开发约定](AGENTS.md) · [进度与版本](docs/progress.md) · [重写方案](docs/rust-rewrite-decision-2026-12-16.md) · [试用版说明](docs/tools-guide.txt)

## 当前开发范围

新会话按[交接清单](docs/handoff.md)修改源码。停止阶段 A 的测试、采样与重复打包，资源优先用于实际产品。安装和交互体验以用户实机反馈为准。以下是当前对齐的交互目标，具体范围和剩余缺口见交接清单。

| 入口 | 用户应看到的结果 |
|---|---|
| 安装完成后选择启动、桌面或开始菜单、再次启动 | 打开真实首页，已有主窗则还原并激活。单屏也能工作。示例消息列表只用于开发 |
| 托盘 | 按原版，左键单击截图，双击打开首页，右键在点击位置显示完整菜单 |
| 贴图 | 新图默认可操作。右键打开菜单，明确选择后仅当前一张穿透。支持按图恢复 |
| 截图工具栏 | 按原版补齐标注选择与编辑、颜色线宽、图形、马赛克、序号、水印、放大镜、识别和输出等真实动作 |
| 划词与剪贴板 | 保留选文、焦点和现有条目。用户没有请求时不抢前台、不改系统剪贴板 |

## 现有版本

- 已交付 `dist/Highlighter-Native-Setup-0.1.0-r2-x64.exe`，未签名。路径选择在快捷方式页面之后，可以手填或浏览。已交付版本仍有上述问题。不要把安装包中的旧说明当成后续产品要求。
- 此前 `ae58e7d` 已增加剪贴板后台收录保留当前选择、Ctrl+J 查看新项、同图识字复用及窗口切换保护。这部分尚未打入 r2。后续构建应配套使用 `highlighter-host.exe`、`highlighter-native.exe` 和 `selection-toolbar.exe`。
- 早期固定目录安装包和便携包只作历史留档。用户没有要求重装、替换原版或发布。

## 源码入口

| 范围 | 位置 |
|---|---|
| 安装完成页、快捷方式、目录选择 | [HighlighterNative.nsi](tools/setup/HighlighterNative.nsi) 和 [Directory.nsh](tools/setup/Directory.nsh) |
| 托盘、单实例与界面唤起 | [宿主](apps/host/src/lib.rs) 和 [工具管理](apps/host/src/tools.rs) |
| 主界面与输入 | [GPUI 首页](apps/ui/src/home.rs)、[入口](apps/ui/src/main.rs) 和 [输入框](apps/ui/src/input.rs) |
| 截图、编辑与贴图 | [窗口事件](apps/host/src/surface.rs)、[工具栏](apps/host/src/surface/editor/toolbar.rs)、[穿透](apps/host/src/surface/pin.rs) |
| 划词与剪贴板 | [划词浮条](tools/paste-lab/src/bin/selection-toolbar.rs)、[面板](apps/ui/src/clipboard.rs)、[交接协议](crates/platform-win/src/session.rs) |
| 平台与录制 | [Windows 适配](crates/platform-win)、[录制模块](apps/recorder) |

[历史报告](docs/benchmarks/README.md)仅供追溯。旧版测试命令及副屏限制已退出日常开发流程。
