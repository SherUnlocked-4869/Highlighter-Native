# Highlighter Native

[![License: MITNC-1.0](https://img.shields.io/badge/License-MITNC--1.0-red.svg)](LICENSE)

Windows 11 x64 桌面应用，使用 Rust、GPUI 和 Win32 重写 Highlighter。

**最近交付为 0.9.3 Windows x64 安装包（2026-12-20 15:30）。** 构建号 `20261220.1529.00008`，文件版本 `0.9.3.8`，基于 `eaf130d302b5`。支持[升级时自动请求退出](docs/progress.md#setup-host-exit-20261220)，可在「关于与更新」核对构建号。

0.9.3 安装包新增独立 `highlighter-ocr.exe`、三份模型和 ONNX Runtime 1.27.0，可在「截图与录制 → 文本识别」查看状态。详见[使用说明](docs/tools-guide.txt)和[本机 OCR 资源清单](apps/ocr/README.md)。

安装包 **35,146,322 字节**，SHA-256 `232bcc8c6f8ef68d4084dedb531db3f4aafd448620a5b64afcbec77472e4c625`，未签名。安装包和校验文件保存在本机 `dist/` 目录。见[构建清单](dist/history/0.9.3-20261220.1529.00008/build.json)和[同版本交付记录](docs/handoff.md#最近交付和安装说明)。

从截图历史点「编辑」，新增标注后按 Ctrl+S 保存。再编辑时可选中这些标注。旧图已合成的笔迹不能拆开。含遮挡、马赛克或越界文字的修订只保留合成图，原图及旧版本仍可能含敏感内容。分享图片请用复制、另存或批量导出。

**本次构建**　同时包含此前的[区域录制](docs/handoff.md#region-recording-delivery)、本地搜索、录屏工作台、剪辑与导出功能。FFmpeg 与 Everything 需另行提供。实机效果待确认。[Winc 的 Windows 选区限制](docs/handoff.md#091-四项实机反馈)仍需留意。

[新会话交接](docs/handoff.md) · [区域录制后的开发清单](docs/development-roadmap.md) · [DeepSeek 接手开发与提示词](docs/deepseek-handoff.md) · [用量页专项说明](docs/usage-handoff.md) · [开发约定](AGENTS.md) · [进度与版本](docs/progress.md) · [重写方案](docs/rust-rewrite-decision-2026-12-16.md) · [使用说明](docs/tools-guide.txt)

## 当前开发范围

新会话按[交接清单](docs/handoff.md)修改源码。停止阶段 A 的测试、采样与重复打包，资源优先用于实际产品。安装和交互体验以用户实机反馈为准。以下是当前对齐的交互目标，具体范围和剩余缺口见交接清单。

| 入口 | 用户应看到的结果 |
|---|---|
| 安装完成后选择启动、桌面或开始菜单、再次启动 | 打开真实首页，已有主窗则还原并激活。单屏也能工作。示例消息列表只用于开发 |
| 托盘 | 按原版，左键单击截图，双击打开首页，右键在点击位置显示完整菜单 |
| 贴图 | 新图默认可操作。右键打开菜单，明确选择后仅当前一张穿透。支持按图恢复 |
| 截图工具栏 | 按原版补齐标注选择与编辑、颜色线宽、图形、马赛克、序号、水印、放大镜、识别和输出等真实动作 |
| 划词与剪贴板 | 保留选文、焦点和现有条目。用户没有请求时不抢前台、不改系统剪贴板 |
| 设备电量 | 在「工具箱 → 设备电量」按需查看名称、类型和电量。含[多品牌外设适配](docs/progress.md#peripheral-battery-multibrand)和[读取器修复](docs/progress.md#peripheral-battery-repair)，实际支持范围取决于设备和驱动。 |

## 现有版本

- [Highlighter Native 0.9.3 安装包](dist/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](dist/Highlighter-Native-Setup-0.9.3-x64.exe.sha256)。已核对 16 项包内文件，未签名。保存工作后可直接运行向导，手动选目录，点击「安装」会请求已安装的 Native 退出。旧版可能需要确认，实机效果待确认。
- 单文件备份 `.hnbackup` 绑定当前 Windows 账户，可另设密码。密码无法找回，不支持跨账户恢复或导入原版 ZIP。普通目录备份中的截图、缩略图、标签和识别文字均为明文。
- 本次安装包的主窗有 13 个一级入口，包含设备电量。独立 AI 对话页和独立翻译页继续排除。已接入页面仍有功能缺口，详见[交接文档](docs/handoff.md)。
- 截图历史默认保留 200 张，图片及手动识别后的文字索引未加密。剪贴板文字和路径累计超过 1 MiB 后回退到 0.5.1 可能无法加载历史。
- 新版录屏项目首次成功写入后使用 V2。降级前请先[导出旧版项目记录，另存视频和分轨](docs/progress.md#recording-rollback-c3)。含隔离条目的剪贴板历史也需要支持 V2 的版本读取。

### 历史版本

- [Highlighter Native 0.9.2 安装包](dist/Highlighter-Native-Setup-0.9.2-x64.exe) · [SHA-256](dist/Highlighter-Native-Setup-0.9.2-x64.exe.sha256)。截图悬停吸附、贴图缩放定位与重绘、剪贴板搜索框圆角和鼠标划词选区查找。

- [Highlighter Native 0.9.1 安装包](dist/Highlighter-Native-Setup-0.9.1-x64.exe) · [SHA-256](dist/Highlighter-Native-Setup-0.9.1-x64.exe.sha256)。统一划词结果窗与剪贴板历史样式，改进浮条边缘、结果窗前置、剪贴板收录、托盘菜单、主窗截图隐藏与恢复和任务栏图标。

- [Highlighter Native 0.9.0 安装包](dist/Highlighter-Native-Setup-0.9.0-x64.exe) · [SHA-256](dist/Highlighter-Native-Setup-0.9.0-x64.exe.sha256)。补充划词选区查找、剪贴板搜索定位和截图历史标注再次编辑。

- [Highlighter Native 0.8.0 安装包](dist/Highlighter-Native-Setup-0.8.0-x64.exe) · [SHA-256](dist/Highlighter-Native-Setup-0.8.0-x64.exe.sha256)。包含界面语言、单文件加密备份及针对 [0.7.0 六项实机反馈](docs/handoff.md#070-实机反馈与源码处理)的修改。0.8.0 仅能查看新版修订的合成图，旧版淘汰历史时可能删除新版需要的底图。

- [Highlighter Native 0.7.0 安装包](dist/Highlighter-Native-Setup-0.7.0-x64.exe) · [SHA-256](dist/Highlighter-Native-Setup-0.7.0-x64.exe.sha256)。旧版看不到 0.8.0 的截图修订和全屏画布记录。

- [Highlighter Native 0.6.0 安装包](dist/Highlighter-Native-Setup-0.6.0-x64.exe) · [SHA-256](dist/Highlighter-Native-Setup-0.6.0-x64.exe.sha256)。先从托盘退出旧 Native，安装时可手动选择目录。未签名、未测试、未代为安装。
- 接入通用、系统与数据设置，针对 0.5.1 用户反馈调整标注绘制、工具栏图标、贴图边界及截图翻译排版。

- [Highlighter Native 0.5.1 安装包](dist/Highlighter-Native-Setup-0.5.1-x64.exe) · [SHA-256](dist/Highlighter-Native-Setup-0.5.1-x64.exe.sha256)。先从托盘退出旧 Native，安装时可手动选择目录。未签名、未测试、未代为安装。
- 根据 0.4.0 用户反馈，改为原生标题栏拖动，合并主窗、划词结果和剪贴板的拖边绘制。剪贴板默认 404 × 500 逻辑像素，手动调整后记住大小。截图选区外增加 46% 黑色遮罩，进入工具栏后恢复系统指针。实际流畅度和多屏效果待确认。
- 从 0.4.0 升级请留意，截图历史默认开启，会在本机保留 200 张未加密的图片。可在「截图与录制」中关闭。详见[使用说明](docs/tools-guide.txt)。

- [Highlighter Native 0.5.0 安装包](dist/Highlighter-Native-Setup-0.5.0-x64.exe) · [SHA-256](dist/Highlighter-Native-Setup-0.5.0-x64.exe.sha256)。先从托盘退出旧 Native，安装时可手动选择目录。未签名、未测试、未代为安装。
- 0.5.0 更新主界面、划词结果和追问、剪贴板历史浏览与粘贴、截图标注和历史编辑。新增逐段双语对照、文字标注、文档识别和图片转文档。视觉模型需要手动启用，相关操作可能向供应商发送选区图片并计费。
- **截图历史默认开启，保留 200 张未加密图片。** 「截图与录制」可关闭记录。普通截图可选「本次不存历史」，长截图仅遵循全局开关。图片剪贴板历史超过 64 MiB 后，回退旧版可能无法加载。详见[使用说明](docs/tools-guide.txt)。

- [Highlighter Native 0.4.0 安装包](dist/Highlighter-Native-Setup-0.4.0-x64.exe) · [SHA-256](dist/Highlighter-Native-Setup-0.4.0-x64.exe.sha256)。先从托盘退出旧 Native，运行安装程序后可手动选择目录。未签名，未测试或代为安装。
- 0.4.0 新增长截图、实时贴图、重新标注、二维码、全屏、焦点窗口和延迟截图。划词可恢复最近对话，剪贴板增加来源应用与容量设置。兼容模式和本地对话归档默认关闭。保存新版剪贴板设置后，旧版可能无法继续记录。操作和限制详见[使用说明](docs/tools-guide.txt)。

- [Highlighter Native 0.3.0 安装包](dist/Highlighter-Native-Setup-0.3.0-x64.exe) · [SHA-256](dist/Highlighter-Native-Setup-0.3.0-x64.exe.sha256)。安装前从托盘退出旧 Native，可手动选择安装位置。未签名，未测试或代为安装。
- 0.3.0 新增模型设置、划词翻译和解释、自定义指令、追问、截图翻译、成品样式、拆图及剪贴板容量管理和分层预览。AI 操作需自行配置供应商，可能产生费用，详见[使用说明](docs/tools-guide.txt)。

- [Highlighter Native 0.2.0 安装包](dist/Highlighter-Native-Setup-0.2.0-x64.exe) 与 [SHA-256](dist/Highlighter-Native-Setup-0.2.0-x64.exe.sha256) 仅保留在本地，未签名。安装前请退出旧 Native。可以输入或浏览选择安装目录。保留原版 Highlighter。
- 0.2.0 包含主界面、划词浮条、剪贴板历史、截图与贴图。自动划词、剪贴板记录和快捷键默认关闭，可在主界面设置。未包含视频录制。本次交付没有运行测试或安装程序。
- 0.1.0 r2、早期固定目录安装包和便携包只作历史留档。

## 源码入口

| 范围 | 位置 |
|---|---|
| 安装完成页、快捷方式、目录选择 | [HighlighterNative.nsi](tools/setup/HighlighterNative.nsi) 和 [Directory.nsh](tools/setup/Directory.nsh) |
| 托盘、单实例与界面唤起 | [宿主](apps/host/src/lib.rs) 和 [工具管理](apps/host/src/tools.rs) |
| 主界面与输入 | [GPUI 首页](apps/ui/src/home.rs)、[入口](apps/ui/src/main.rs) 和 [输入框](apps/ui/src/input.rs) |
| 截图、编辑与贴图 | [窗口事件](apps/host/src/surface.rs)、[工具栏](apps/host/src/surface/editor/toolbar.rs)、[穿透](apps/host/src/surface/pin.rs) |
| 本机识字与文档 | [识别入口](apps/host/src/local_ocr.rs)、[独立识别进程](apps/ocr)、[文本识别设置](apps/ui/src/home/ocr.rs)、[文档编辑](apps/ui/src/document.rs) |
| 划词与剪贴板 | [划词浮条](tools/paste-lab/src/bin/selection-toolbar.rs)、[面板](apps/ui/src/clipboard.rs)、[交接协议](crates/platform-win/src/session.rs) |
| 平台与录制 | [Windows 适配](crates/platform-win)、[录制模块](apps/recorder) |

[历史报告](docs/benchmarks/README.md)仅供追溯。旧版测试命令及副屏限制已退出日常开发流程。

## 许可协议

本项目自有代码采用 [MIT + NO CLAUDE License（MITNC-1.0）](LICENSE)，上游说明见 <https://github.com/the-shop/mitnc/tree/main>。该协议以 MIT 条款为基础，明确排除 Anthropic, PBC 及其关联方；它属于 source-available 许可，不是 OSI 认可的开源许可。

第三方依赖、[GPUI 衍生示例](apps/ui/LICENSE-GPUI)、[供应商图标](apps/ui/assets/providers/LICENSE-LobeHub.txt)，以及[设备电量读取器](apps/battery-reader/Cargo.toml)中来自 Octans / X-Battery 的 GPL-3.0-only 部分仍适用各自原有许可，不在本次变更范围内。
