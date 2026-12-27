# Highlighter Native

[![License: MITNC-1.1](https://img.shields.io/badge/License-MITNC--1.1-red.svg)](LICENSE)

Windows 11 x64 桌面应用，使用 Rust、GPUI 和 Win32 重写 Highlighter。

**[最近交付的 Windows x64 安装包、构建清单和校验值](docs/handoff.md#latest-build)**　请在「关于与更新」按完整构建号核对本机版本。安装目录可手选，支持[升级时自动请求退出](docs/progress.md#setup-host-exit-20261220)。

安装包包含独立 `highlighter-ocr.exe`、三份模型和 ONNX Runtime 1.27.0，可在「设置 → 文字识别」查看状态。详见[使用说明](docs/tools-guide.txt)和[本机 OCR 资源清单](apps/ocr/README.md)。

[0.9.4 开发计划](docs/experience-20261225/development-plan.md)和[上一轮体验改进](docs/experience-20261224/development-plan.md)按批次区分源码实现、离线验证、制包和实机反馈。历史安装包及校验文件保留在本机 `dist/`，见[历次交付](docs/handoff.md#最近交付和安装说明)。

从截图历史点「编辑」，新增标注后按 Ctrl+S 保存。再编辑时可选中这些标注。旧图已合成的笔迹不能拆开。含遮挡、马赛克或越界文字的修订只保留合成图，原图及旧版本仍可能含敏感内容。分享图片请用复制、另存或批量导出。

**0.9.4.9 已制包**　包含[前三批 28 项改进](docs/github-exploration-20261227/validation.md)和[原清单的「已完成」分组](docs/todo/validation.md#todo-list-completions-20261227)。可在主窗按 Ctrl+K 搜索「文件篮」「按宽分页」「比较文本」等入口。[构建校验](docs/progress.md#github-setup-20261227) · [离线复验样本](docs/github-exploration-20261227/samples.html)

**待办清单**　支持托盘快记、识字转入、前置任务、桌面小窗与到点提醒。见[使用与验收示例](docs/todo/validation.md)。

**近期改进**　截图历史选两张即可对比，长截图暂停后可撤回上一段。剪贴板可按时间和来源筛选，托盘可按应用暂停自动划词。表格识别可框选复制，录屏标记可整理成 Markdown 与配图。

同时包含此前的[区域录制](docs/handoff.md#region-recording-delivery)、本地搜索、录屏工作台、剪辑与导出功能。FFmpeg 与 Everything 需另行提供。实机效果待确认。[Winc 的 Windows 选区限制](docs/handoff.md#091-四项实机反馈)仍需留意。

[新会话交接](docs/handoff.md) · [区域录制后的开发清单](docs/development-roadmap.md) · [DeepSeek 接手开发与提示词](docs/deepseek-handoff.md) · [用量页专项说明](docs/usage-handoff.md) · [开发约定](AGENTS.md) · [进度与版本](docs/progress.md) · [重写方案](docs/rust-rewrite-decision-2026-12-16.md) · [使用说明](docs/tools-guide.txt)

## 当前开发范围

**待办清单已纳入 0.9.4.3。** 在「工作区 → 待办清单」查看下一步可做的任务。用托盘「快记待办」记一句话，或把划词、剪贴板、截图识字和录屏标记转成任务。见[功能清单与原型](docs/todo-feature-list.md)和[原生实现与验收记录](docs/todo/validation.md)。

**0.9.4.6 待办交互与 AI 转入**　新建和快记支持选择前置任务。「转为待办」可手动整理，或点击「AI 分析」提取可编辑的关联草稿。调整了菜单定位、标星反馈、小窗收放和划词转入窗口拖动。见[模型设置与复验步骤](docs/todo/validation.md#todo-analysis-20261227)。

**0.9.4.5 待办反馈修复**　「我的清单」已移到待办页内，未指定清单的任务显示为「未分类」。新建时可填标签，选日期后可用滑块调整小时和分钟。支持按关键字、标签、截止及创建日期区间组合查询。桌面小窗的启动请求已移到后台。见[六项复验步骤及升级提示](docs/todo/validation.md#todo-feedback-20261226)。

**0.9.4.4 待办增强**　新增周历和月历、拖动排期、智能清单、多次提醒、小窗透明度与贴边收起、依赖关系图。见[新版使用与核验步骤](docs/todo/validation.md#todo-enhancements)。

**12 月 26 日交付**　[GitHub 同类项目调研](docs/experience-20261226/README.md)中的 21 项改进已按[五批计划](docs/experience-20261226/development-plan.md#status)纳入 0.9.4.2。包括长截图遮挡暂停、录音中断保全、截图切屏、选段翻译、按筛选清理剪贴板、历史找不同、仅录目标应用声音和贴图编组。详见[逐项验收与未测边界](docs/experience-20261226/validation.md)。

开发按[交接清单](docs/handoff.md)推进，使用合成或脱敏样本做离线检查。以下列出交互目标，安装与实机体验以用户反馈为准。

| 入口 | 用户应看到的结果 |
|---|---|
| 安装完成后选择启动、桌面或开始菜单、再次启动 | 打开真实首页，已有主窗则还原并激活。单屏也能工作。示例消息列表只用于开发 |
| 托盘 | 默认左键单击截图，双击打开首页，右键在点击位置显示完整菜单。开启「单击立即截图」时可从右键菜单回到首页 |
| 待办清单 | 按 N 新建，Ctrl+F 搜当前视图。多行可按顺序创建，完成前置后显示后续。小窗与主窗使用同一份本地清单 |
| 贴图 | 新图默认可操作。右键打开菜单，明确选择后仅当前一张穿透。支持按图恢复 |
| 截图工具栏 | 按原版补齐标注选择与编辑、颜色线宽、图形、马赛克、序号、水印、放大镜、识别和输出等真实动作 |
| 划词与剪贴板 | 保留选文、焦点和现有条目。用户没有请求时不抢前台、不改系统剪贴板 |
| 设备电量 | 在「概览 → 设备电量」按需查看名称、类型、电量和上次读取时间。含[多品牌外设适配](docs/progress.md#peripheral-battery-multibrand)和[读取器修复](docs/progress.md#peripheral-battery-repair)，实际支持范围取决于设备和驱动。 |

## 现有版本

- [Highlighter Native 0.9.4.6 安装包](dist/Highlighter-Native-Setup-0.9.4-x64.exe) · [SHA-256](dist/Highlighter-Native-Setup-0.9.4-x64.exe.sha256) · [构建记录](docs/progress.md#todo-analysis-setup-20261227)。构建号 `20261227.1147.00006`，本地未签名。向导允许手动选择目录。升级前请保存工作，在「设置 → 数据与备份」勾选「待办清单」备份。写入创建时间或带日期区间的常用筛选后，回退到 0.9.4.4 或更早版本时需要升级前的备份。
- 单文件备份 `.hnbackup` 绑定当前 Windows 账户，可另设密码。密码无法找回，不支持跨账户恢复。可在「设置 → 数据与备份」预览未加密原版 ZIP 中的截图并选择导入。普通目录备份中的截图、缩略图、标签和识别文字均为明文。
- [0.9.4.3 的主窗导航](apps/ui/src/home/navigation.rs)在「工作区」加入待办清单后，共有 8 个主入口和 16 个设置入口。原有的快捷操作、截图历史、录屏、剪贴板历史、本地搜索、用量统计和设备电量入口保留。独立 AI 对话页和独立翻译页继续排除。
- 「设置 → 快捷键」增加「快记待办」后共 [28 条](apps/host/src/home.rs)。快记和本地搜索默认不绑定，旧版升级保留已有选择。Ctrl+K 可搜索，Shift+Enter 定位改键。Ctrl+Shift+F10 可退出全部贴图穿透。
- 截图历史默认保留 200 张，图片及手动识别后的文字索引未加密。剪贴板文字和路径累计超过 1 MiB 后回退到 0.5.1 可能无法加载历史。
- 新版录屏项目首次成功写入后使用 V2。降级前请先[导出旧版项目记录，另存视频和分轨](docs/progress.md#recording-rollback-c3)。含隔离条目的剪贴板历史也需要支持 V2 的版本读取。

### 历史版本

- [Highlighter Native 0.9.4.4 安装包](dist/history/0.9.4-20261226.2324.00004/Highlighter-Native-Setup-0.9.4-x64.exe) · [SHA-256](dist/history/0.9.4-20261226.2324.00004/Highlighter-Native-Setup-0.9.4-x64.exe.sha256) · [构建记录](docs/progress.md#todo-enhancements-setup-20261226)。构建号 `20261226.2324.00004`，含六项待办增强，未签名。
- [Highlighter Native 0.9.4.3 安装包](dist/history/0.9.4-20261226.2143.00003/Highlighter-Native-Setup-0.9.4-x64.exe) · [SHA-256](dist/history/0.9.4-20261226.2143.00003/Highlighter-Native-Setup-0.9.4-x64.exe.sha256) · [构建记录](docs/progress.md#todo-setup-20261226)。构建号 `20261226.2143.00003`，含首版待办，未签名。
- [Highlighter Native 0.9.4.1 安装包](dist/history/0.9.4-20261225.1806.00001/Highlighter-Native-Setup-0.9.4-x64.exe) · [SHA-256](dist/history/0.9.4-20261225.1806.00001/Highlighter-Native-Setup-0.9.4-x64.exe.sha256) · [构建记录](docs/progress.md#experience-setup-20261225)。构建号 `20261225.1806.00001`，未签名。
- [Highlighter Native 0.9.3.21 安装包](dist/history/0.9.3-20261225.1435.00021/Highlighter-Native-Setup-0.9.3-x64.exe) · [SHA-256](dist/history/0.9.3-20261225.1435.00021/Highlighter-Native-Setup-0.9.3-x64.exe.sha256)。已核对 17 项包内文件，含 MITNC-1.1 许可及截图、划词工具栏文字优化。未签名。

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

本项目自有代码采用 [MIT + No Capture License（MITNC-1.1）](LICENSE)。该协议属于源码可用（source-available）许可，未经 OSI 认可。符合许可条件的用户可以修改、分发和商用。第 2 条根据 AI 模型训练、研究限制和访问权限等行为界定排除对象及例外，详见[上游 1.1 说明](https://github.com/the-shop/mitnc/blob/v1.1/README.md)。

第三方依赖、[GPUI 衍生示例](apps/ui/LICENSE-GPUI)、[供应商图标](apps/ui/assets/providers/LICENSE-LobeHub.txt)，以及[设备电量读取器](apps/battery-reader/Cargo.toml)中来自 Octans / X-Battery 的 GPL-3.0-only 部分仍适用各自原有许可，不在本次变更范围内。
