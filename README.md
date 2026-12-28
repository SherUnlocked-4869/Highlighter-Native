# Highlighter Native

[![License: MITNC-1.1](https://img.shields.io/badge/License-MITNC--1.1-red.svg)](LICENSE)

Windows 11 x64 桌面应用，使用 Rust、GPUI 和 Win32 重写 Highlighter。

[下载最新版 Windows x64 安装包](https://github.com/SherUnlocked-4869/Highlighter-Native/releases/latest) · [截图工具栏与操作预览](docs/capture-toolbar/interaction/README.md)

[最近交付与历次构建](docs/progress.md) · [使用说明](docs/tools-guide.txt) · [离线样本](docs/github-exploration-20261227/samples.html) · [待办操作示例](docs/todo/validation.md) · [实测记录](docs/benchmarks/README.md)

安装向导可手选目录。升级前保存工作并结束录制，在「设置 → 数据与备份」备份需要的数据，待办清单需单独勾选。可在「设置 → 关于与更新」核对完整构建号。历史安装包保留在本机 [dist/history](dist/history/)。

安装包包含[本机识字组件](apps/ocr/README.md)。录屏与本地搜索所用的 FFmpeg 和 Everything 需另行提供。

## 常用入口

| 入口 | 用户应看到的结果 |
|---|---|
| 安装完成后选择启动、桌面或开始菜单、再次启动 | 打开真实首页，已有主窗则还原并激活。单屏也能工作 |
| 托盘 | 默认左键单击截图，双击打开首页，右键在点击位置显示完整菜单。开启「单击立即截图」时可从右键菜单回到首页 |
| 待办清单 | 按 N 新建，Ctrl+F 搜当前视图。多行可按顺序创建，完成前置后显示后续。小窗与主窗使用同一份本地清单 |
| 贴图 | 新图默认可操作。右键打开菜单，明确选择后仅当前一张穿透。支持按图恢复 |
| 截图工具栏 | 可使用标注选择与编辑、颜色线宽、图形、马赛克、序号、水印、放大镜、识别和输出等工具 |
| 划词与剪贴板 | 保留选文、焦点和现有条目。用户没有请求时不抢前台、不改系统剪贴板 |
| 设备电量 | 在「概览 → 设备电量」按需查看名称、类型、电量和上次读取时间。含[多品牌外设适配](docs/progress.md#peripheral-battery-multibrand)和[读取器修复](docs/progress.md#peripheral-battery-repair)，实际支持范围取决于设备和驱动。 |

## 数据与回退

从截图历史点「编辑」，新增标注后按 Ctrl+S 保存。再编辑时可选中这些标注。旧图已合成的笔迹不能拆开。含遮挡、马赛克或越界文字的修订只保留合成图，原图及旧版本仍可能含敏感内容。分享图片请用复制、另存或批量导出。

- 单文件备份 `.hnbackup` 绑定当前 Windows 账户，可另设密码。密码无法找回，不支持跨账户恢复。可在「设置 → 数据与备份」预览未加密原版 ZIP 中的截图并选择导入。普通目录备份中的截图、缩略图、标签和识别文字均为明文。
- 写入待办创建时间或带日期区间的常用筛选后，回退到 0.9.4.4 或更早版本需要升级前的备份。
- 截图历史默认保留 200 张，图片及手动识别后的文字索引未加密。剪贴板文字和路径累计超过 1 MiB 后回退到 0.5.1 可能无法加载历史。
- 新版录屏项目首次成功写入后使用 V2。降级前请先[导出旧版项目记录，另存视频和分轨](docs/progress.md#recording-rollback-c3)。含隔离条目的剪贴板历史也需要支持 V2 的版本读取。

## 设计与验证

[截图工具栏原型](docs/capture-toolbar/preview.html) · [原生截图对比](docs/capture-toolbar/native/README.md) · [主窗原型](docs/navigation-redesign/v2/preview.html) · [待办原型](docs/todo/preview.html) · [交互示例](docs/github-exploration-20261227/index.html)

## 许可协议

本项目自有代码采用 [MIT + No Capture License（MITNC-1.1）](LICENSE)。该协议属于源码可用（source-available）许可，未经 OSI 认可。符合许可条件的用户可以修改、分发和商用。第 2 条根据 AI 模型训练、研究限制和访问权限等行为界定排除对象及例外，详见[上游 1.1 说明](https://github.com/the-shop/mitnc/blob/v1.1/README.md)。

第三方依赖、[GPUI 衍生示例](apps/ui/LICENSE-GPUI)、[供应商图标](apps/ui/assets/providers/LICENSE-LobeHub.txt)，以及[设备电量读取器](apps/battery-reader/Cargo.toml)中来自 Octans / X-Battery 的 GPL-3.0-only 部分仍适用各自原有许可，不在本次变更范围内。
