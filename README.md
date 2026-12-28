# Highlighter Native

Highlighter Native 是一款面向 **Windows 11 x64** 的截图与桌面工具，使用 Rust、GPUI 和 Win32 构建。框选屏幕上的内容后，你可以标注、遮挡或贴图，也可以在本机识别文字，把会议纪要整理成待办清单。

**[下载 Windows x64 安装包](https://github.com/SherUnlocked-4869/Highlighter-Native/releases/latest)** · [操作手册](docs/tools-guide.txt) · [版本与验证记录](docs/progress.md) · [开发与构建](#开发与构建) · [许可](#许可)

![操作示意图。框选会议纪要中的三行文字，选择识字转待办和按顺序做。确认文案完成后，接下来制作海报，发布海报仍在等待。](docs/readme/capture-to-todo.svg)

## 第一次使用

安装需要 Microsoft Visual C++ v14 x64 运行库，仅对当前 Windows 账户生效。升级前请先保存工作、结束录制并[备份数据](#历史与备份)。

1. 从发布页下载 x64 安装包。[0.9.5 版](https://github.com/SherUnlocked-4869/Highlighter-Native/releases/tag/v0.9.5)安装包未签名，可用 PowerShell 的 `Get-FileHash` 核对同页 `.sha256` 文件中的校验值。安装向导中可自选目录。
2. 启动后**单击托盘图标**，或在主窗选择「快捷操作 → 截图 → 区域截图」，拖出选区。默认双击托盘图标可回到主窗，右键打开菜单。
3. 在普通截图画布上按 <kbd>F4</kbd> 画箭头，按 <kbd>F5</kbd> 加实心遮挡。按 <kbd>Ctrl</kbd> + <kbd>C</kbd> 复制，按 <kbd>Ctrl</kbd> + <kbd>S</kbd> 保存，或点「贴图」把选区留在桌面上。

新安装默认不绑定全局截图键。要改键，在主窗按 <kbd>Ctrl</kbd> + <kbd>K</kbd> 搜「快捷键」。截图时打开「更多」可以搜索工具，也能把两个常用工具固定到主栏。升级后如果仍显示完整工具栏，可在「设置 → 截图与保存」开启「精简截图工具栏」。

| 标注截图 | 提取表格 |
| :---: | :---: |
| [![箭头工具选中后，第二排显示颜色、线宽和端点选项](docs/capture-toolbar/interaction/native/direct-arrow.png)](docs/capture-toolbar/interaction/README.md) | [![表格识别结果中的异常间隔、选中单元格和行列指引](docs/github-exploration-20261227/interface/table.png)](docs/github-exploration-20261227/interface/README.md) |
| 切换工具时，贴图、保存和复制留在原位。 | 核对疑点后，复制选区或导出 XLSX。 |

两张预览均由原生绘制代码使用合成数据生成。点击图片可查看对应的操作说明和更多样例。

## 把会议纪要变成待办

框选页首示意图左侧的「确认文案」「制作海报」「发布海报」三行文字，打开「更多 → 识字转待办」。核对识别结果，取消勾选无关行，再选择创建方式。

| 创建方式 | 这三行文字会变成什么 |
| --- | --- |
| **按顺序做** | 点「创建 3 项」后，「接下来」先显示「确认文案」。完成它，「制作海报」才会出现。 |
| **逐行拆分** | 三项可以分别完成，适合互不依赖的事项。 |
| **存为一条** | 用「确认文案」做标题，其余两行放进备注。 |

以上操作在本机完成。划词工具栏、剪贴板历史、截图历史和录屏标记也有[转为待办](docs/todo/validation.md)入口，已有的任务列表还可以从 Markdown 或 CSV 文件导入。

在「工作区 → 待办清单」按 <kbd>N</kbd> 新建，按 <kbd>Ctrl</kbd> + <kbd>F</kbd> 搜当前视图。打开「桌面小窗」后，不用切回主窗也能添加和勾选任务。

## 常用工具

### 工作区

- **快捷操作**里可以延迟截图、滚动截长图、识别二维码或提取表格。长按或右键单击截图工具栏的「贴图」，还可以选择「贴图并复制」或「拆图」。
- **截图历史**支持按标签找图，手动识别后还能搜图中文字。打开旧图可以重新标注，多选图片可以拼图或导出 PDF。
- **录屏**支持全屏、窗口和区域录制。给视频加标记、剪辑后，可导出 MP4、WebM 或 GIF。需另备 FFmpeg，默认的 MP4 录制需要 libx264，有声录制还需要 AAC。

### 划词、剪贴板与搜索

- 在「设置 → 划词工具」配置**划词工具栏**，选中文字后即可复制、合并为一行、搜索或翻译。自动划词默认关闭，可设置快捷键手动呼出。
- 在「设置 → 剪贴板」启用记录后，打开「工具 → **剪贴板历史**」找回文字、图片和文件路径，也能比较两段文字或合并复制。
- 「工具 → **本地搜索**」按文件名或路径查找文件，可直接打开或定位到所在目录。需另行安装并运行 Everything。

### 概览

- **用量统计**默认关闭。开启后，从本机 Codex、DeepSeek Harness 和 OpenCode 的记录中汇总 Token、活动时间与估算费用，可按项目、模型和日期筛选。
- **设备电量**显示外设电量和上次读取时间，支持手动刷新。[读取范围](apps/battery-reader/README.md)取决于设备、连接方式和驱动。

## 识别与翻译

只想复制文字时，选择「文字识别」即可，无需配置模型。安装包内含[本机识字组件](apps/ocr/README.md)，使用 PaddleOCR 识别简体中文和英文。组件缺失或加载失败时会尝试 Windows OCR，后者需要相应的系统识别语言包。

```mermaid
flowchart TD
    A("截图选区") --> B("本机文字识别")
    B -->|复制文字| C("系统剪贴板")
    B -->|"截图翻译<br/>发送文字和指令"| D("所选模型")
    A -->|"图片翻译<br/>发送图片和指令"| D
    classDef local fill:#e9f3ff,stroke:#387bc9,color:#13467b
    classDef model fill:#fff2d8,stroke:#be8124,color:#784800
    class A,B,C local
    class D model
```

在「设置 → 模型与翻译」核对服务地址和各功能使用的模型。**图片翻译会发送选区图片**，截图翻译会发送识别文字和翻译指令。待办里的「AI 分析」会发送勾选的文字及本地日期、时间和星期，返回的建议需核对后再创建。

## 历史与备份

- **截取敏感内容时**，可勾选「本次不存历史」。截图历史默认保留最近 200 张，历史图片和识别文字索引未加密。可在「设置 → 截图与保存」关闭记录。
- **分享前**，可用「更多 → 一键隐私涂抹」在本机查找中国大陆手机号、身份证号、邮箱和 API 密钥或令牌。银行卡号和 IPv4 地址需另行勾选。请放大检查，用 <kbd>F5</kbd> 补遮遗漏的内容。遮挡不会清除已有的原图和旧版本。
- **升级前**，打开「设置 → 数据与备份」，按需另选「待办清单」和「划词对话」。单文件备份 `.hnbackup` 仅供本机当前 Windows 账户恢复，可额外设置密码。目录备份中的截图和识别文字为明文。录屏原片和分轨请单独保存。

## 开发与构建

开始菜单和桌面快捷方式启动 `highlighter-host.exe`。宿主管理托盘、全局快捷键、截图和录制，按需打开界面与辅助程序。下图展示安装包中五个程序的主要调用关系。

```mermaid
flowchart LR
    H("highlighter-host<br/>Win32 宿主") --> U("highlighter-native<br/>GPUI 主窗与工具窗口")
    H --> S("selection-toolbar<br/>划词工具栏")
    H --> O("highlighter-ocr<br/>本机识字")
    U --> B("highlighter-battery<br/>外设电量读取器")
    classDef host fill:#1765c7,stroke:#1765c7,color:#fff
    classDef child fill:#e9f3ff,stroke:#387bc9,color:#13467b
    class H host
    class U,S,O,B child
```

[宿主](apps/host/src/)与[界面](apps/ui/src/)共用 [Windows 平台层](crates/platform-win/src/)。[划词工具栏](tools/paste-lab/src/bin/selection-toolbar.rs)由 `paste-lab` 构建，[识字组件](apps/ocr/Cargo.toml)使用独立的 Cargo 工作区和锁文件。

### 检查源码

在 Windows x64 上准备 Git、rustup、MSVC C++ 构建工具和 Windows SDK。在仓库根目录安装 [rust-toolchain.toml](rust-toolchain.toml) 固定的工具链，再分别检查宿主、界面和识字组件。最后一项仓库检查需要 Python 3。

```powershell
rustup toolchain install 1.100.1-x86_64-pc-windows-msvc --profile minimal --component rustfmt,clippy
cargo check --locked --no-default-features -p highlighter-host -p highlighter-native
cargo check --locked --manifest-path apps/ocr/Cargo.toml
python -B tools/test_repository.py
```

### 构建安装包

[制包脚本](tools/setup/build.ps1)使用离线编译。先准备 PowerShell 7.2 及以上版本、NSIS 3 和 7-Zip，再按[资源清单](apps/ocr/resources.json)的 `source` 文件名将模型和运行库放到 `.tmp-ocr-resources/`，同目录放入 `onnxruntime-LICENSE.txt` 和 `onnxruntime-ThirdPartyNotices.txt`。

```powershell
cargo fetch --locked --target x86_64-pc-windows-msvc
cargo fetch --locked --target x86_64-pc-windows-msvc --manifest-path apps/ocr/Cargo.toml
./tools/setup/build.ps1 -VerifyPayload
```

安装包和校验文件输出到 `dist/`，构建记录保存在 `dist/history/`。脚本会拒绝覆盖同名安装包。更多检查见 [CI 工作流](.github/workflows/contracts.yml) 和 [基准测试记录](docs/benchmarks/README.md)。

## 许可

项目自有部分采用 [MIT + No Capture License（MITNC-1.1）](LICENSE)，属于源码可用许可，未经 OSI 认可。使用、修改或分发前请阅读许可全文，尤其是第 2 条的排除条件和例外。

[GPUI 衍生示例](apps/ui/LICENSE-GPUI)、[供应商图标](apps/ui/assets/providers/LICENSE-LobeHub.txt)与其他第三方依赖各自遵循原许可。[外设电量读取器](apps/battery-reader/README.md)采用 GPL-3.0-only，包含来自 Octans 和 X-Battery 的代码。
