# Highlighter Native · 前三批 28 项开发结果与复验清单

2026-12-27 · [合并记录](../progress.md#github-first-three-20261227) · [原始 55 项排序](README.md#all) · [使用说明](../tools-guide.txt) · [离线验收样本](samples.html)

**28 项已纳入 [0.9.4.9](../progress.md#github-setup-20261227)，离线验证与制包校验完成，实机待确认。** 先在 `main@1e6a316` 上提交四份开发设计 `aed3ce4`，随后分四路开发、交叉复核并本地提交。保留现有主窗口、托盘和各工具入口。第四批 17 项、第五批 10 项仍是研究建议。

[Windows x64 Setup](../../dist/history/0.9.4-20261227.1856.00009/Highlighter-Native-Setup-0.9.4-x64.exe) 的构建号为 `20261227.1856.00009`，制包源码 `573ef868f0f8`，包含[原清单已完成分组](../progress.md#todo-list-completions-20261227)。上一版 [0.9.4.8](../progress.md#todo-transfer-setup-20261227) 不含这些改动。未安装、启动产品、推送或运行远端 CI。

**界面修订已纳入 [0.9.4.10](../progress.md#github-ui-setup-20261227)**　复验表格预览、取色和量间距请使用新包，参见[28 项界面复核和 7 张样图](interface/README.md)。上面的 0.9.4.9 不含这些修订。

## 先从哪里试

- **交付几份附件**　在主窗按 Ctrl+K 搜「文件篮」，定位「打开本地搜索」。分几次搜索点「暂存」，从「已选 N」检查名称和目录，一次复制或拖出。试填名称不会真的改文件。若交付前有文件变化，重新核对当前清单。
- **核对一份截出来的表**　打开表格识别，用「下一处」核对疑似合并。选编号列查空值和重号，再开行列跟读。保存局部工作簿时检查选区内的编号和前导零。
- **整理一组截图**　单选一张竖长图试「按宽分页」。选择 2–9 张试「拼成一张」。清理前点「相关待办」，核对所有现存版本，必要时排除关联记录。
- **剪一段录屏**　在有声音和至少两个标记的项目上先试「只找无声且静止」，试听再选择。移除后对比章节时间和标记间隔，章节随当前剪辑，间隔仍按原片。撤销一次应还原整批。
- **减少文本误读**　对两条剪贴板纯文本用「比较」看空白和换行。若需转为待办，在草稿核对分析依据，在重复设置里预演下次日期。真实模型请求仍需使用者明确发起。

`6ae2acf` 扩展了 [Ctrl+K 完整词组](../../apps/ui/src/home/search.rs)。搜索定位到已有页面、操作或区域，需要上下文的按钮会在选图、勾选或打开项目后出现。检索本身不会启动录制、复制或上传。

## 逐项台账

前三批按原始顺序核对。每行链接到对应验证记录，首个实现列用于追溯，后续修正和真实适用限制见分项记录。每项目前都待安装后的实际操作确认。

[桌面与搜索 7 项](validation-desktop.md) · [文本与待办 6 项](validation-text.md) · [图库 5 项](validation-gallery.md) · [截图、识字、表格与录屏 10 项](validation-native.md)

<a id="batch-a"></a>
### 第一批 · 先核查的 8 项

| 顺序 | 验证记录 | 首个实现 | 实际入口和结果 | 实机仍需核对 |
|---|---|---|---|---|
| A01 | [R01](validation-native.md#r01) | `e545705` | 识别表格点「下一处」，可另查某一列空值重号。 | 用真实表头、跨行与前导零核对工作簿。 |
| A02 | [D01](validation-desktop.md#提交与实际操作) | `0ef8cd3` | 本地搜索「复制文件」写文件列表，「复制路径」写文本。 | 登录后首次复制、竞争与外部粘贴。 |
| A03 | [D06](validation-desktop.md#提交与实际操作) | `cd87b76` | Space 预览原始 JSON，可选排版。Ctrl+F 只查当前预览。 | 实际编码、输入法及长行滚动。 |
| A04 | [R02](validation-native.md#r02) | `7adcfc9` | 点历史识别范围，单张仔细识别，看完再替换。 | 真实小字命中、长图分带与取消。 |
| A05 | [D02](validation-desktop.md#提交与实际操作) | `74a5ce9` | 游戏模式提示双击回主窗。4 张起分层列出穿透贴图。 | 多屏菜单、悬停指示和键盘归焦。 |
| A06 | [V07](validation-native.md#v07) | `b79bb17` | 「空闲片段」联合查静音与静止，逐处试听，勾选后整批移除。 | 真实分轨、轻声、动作、取消与撤销。 |
| A07 | [P01](validation-desktop.md#提交与实际操作) | `fcc02d1` | 隐藏搜索面板时清理其他查询的缓存，保留当前词和附件选择。 | 真实 Everything 重开首行与常驻内存。 |
| A08 | [P02](validation-gallery.md#p02) | `0825335` | 普通截图预览 Esc 取消解码，随后处理最后一次选择。 | 4K 首帧、连续切图和资源占用。 |

<a id="batch-b"></a>
### 第二批 · 优先试用的 10 项

| 顺序 | 验证记录 | 首个实现 | 实际入口和结果 | 实机仍需核对 |
|---|---|---|---|---|
| B01 | [T01](validation-text.md#提交与操作) | `baec514` | 待办转入「核对时间」回看勾选范围中的原句和推算时刻。 | 真实模型与跨日通知的含义。 |
| B02 | [D03](validation-desktop.md#提交与实际操作) | `0c414c3` | 跨关键词「暂存」，「已选 N」整批复制或拖出。 | 真实拖放目标、文件变化及隐藏超时。 |
| B03 | [V01](validation-gallery.md#v01) | `1c3f7f9` | 单选竖长图「导出 PDF → 按宽分页」，校正切口。 | 实际打印、窄图、重名和权限。 |
| B04 | [R03](validation-native.md#r03) | `e829258` | 多码按位置选，支持键盘与继续查找，敏感码先隐藏。 | 真实旋转、模糊码和屏幕边缘布局。 |
| B05 | [T03](validation-text.md#提交与操作) | `883769c` | 剪贴板「合并」勾两条纯文本后比较，定位空白和换行。 | 长文滚动、复杂字符与焦点。 |
| B06 | [T02](validation-text.md#提交与操作) | `0ac5a86` | 翻译对照检查实际送出的数字、常见单位及占位符。 | 真实译文、手改和换段后的提示。 |
| B07 | [R04](validation-gallery.md#r04) | `71230e9` | 查看各版本「相关待办」，手动清理可排除关联截图。 | 与待办并发保存及数据目录切换。 |
| B08 | [V02](validation-gallery.md#v02) | `020a3c1` | 历史勾选 2–9 张「拼成一张」，核对编号、说明和 PNG。 | 字体、遮挡成品及另存对话框。 |
| B09 | [U03](validation-text.md#提交与操作) | `a765be8` | 文字详情选中会期或时间戳「换成本地时间」。 | 本机时区、跨日、回拨与复制。 |
| B10 | [U05](validation-gallery.md#u05) | `de09544` | 普通单图「按颜色看」，点图例，按住对照成品。 | 细线、缩放、滚动后取点。 |

<a id="batch-c"></a>
### 第三批 · 10 项小改动

| 顺序 | 验证记录 | 首个实现 | 实际入口和结果 | 实机仍需核对 |
|---|---|---|---|---|
| C01 | [F03](validation-native.md#f03) | `4ba4016` | 长贴图翻页后按实际位移在边缘短暂提示交界。 | 反向、末页与切换焦点。 |
| C02 | [F06](validation-native.md#f06) | `040872d` | 表格预览「行列跟读」随活动格变化。 | 窄窗、键盘扩选和屏幕可读性。 |
| C03 | [T06](validation-text.md#提交与操作) | `8908a71` | 「设置重复」查看若现在完成后的日期和最早提醒。 | 实际完成、通知与保存冲突。 |
| C04 | [D08](validation-desktop.md#提交与实际操作) | `d7449b6` | 快捷键「需处理」筛选和定位同键、未保存、注册失败等状态。 | 真实注册冲突、暂停与清除。 |
| C05 | [V05](validation-native.md#v05) | `8337bad` | 未标注静态截图取色时按 C，锁定两色后按 Ctrl+Enter。 | 混合缩放、取点与私密复制。 |
| C06 | [R05](validation-text.md#提交与操作) | `6d232f3` | 完整带单位的选文在划词浮条显示本地换算。 | 外部应用、浮条空间和 Shift 复制。 |
| C07 | [V06](validation-native.md#v06) | `c5344df` | 截图「更多 → 量间距」，方向键逐个物理像素调整。 | 不同显示器上选点、重选及边缘。 |
| C08 | [V09](validation-native.md#v09) | `a0c9c25` | 录屏「复制章节时间」，核对当前剪辑并改本次标题。 | 另存成片时间与外部粘贴结果。 |
| C09 | [F05](validation-native.md#f05) | `88ec676` | 录屏「标记间隔」按原片比较相邻标记，可选基准。 | 暂停、标记密集、长项目与换项目。 |
| C10 | [U02](validation-desktop.md#提交与实际操作) | `066b6f1` | 单行或整组「检查名称」试填目标目录和文件名。 | 系统输入法、外部目标限制及撤销试填。 |

## 合并验证

以下工作区检查的产品源码截至 `35b2aa438585`，运行在 Windows x64。常规测试同时覆盖既有功能和本次新增回归。分项记录的定向用例包含在这里，不能把各表的数字直接相加。合成数据不会被计为实机确认。

| 检查 | 结果 | 口径 |
|---|---|---|
| 全工作区所有目标 | 通过 | `cargo check`，含测试目标 |
| Debug 库和二进制单元测试 | 1,215 通过，0 失败，35 默认忽略 | 不执行安装和进程集成入口 |
| Release 库和二进制单元测试 | 1,215 通过，0 失败，38 默认忽略 | 含发布构建专用的可选测试 |
| GPUI TestPlatform | 145 通过，0 失败 | 覆盖 10 个测试模块，含已有待办。各组及隔离范围见下表 |
| Release 合成音视频 | 宿主 7、界面 1 通过 | 显式选跑默认忽略项，含短音保护、分轨、编号帧、恢复与实际编码 |
| Release 另选性能用例 | 预览及识字范围查找各 1 通过 | `4a00edd` 时已单独执行，未用于推算实际启动和常驻内存 |
| 集成及文档测试 | 所有测试目标编译通过，文档用例 0 项 | [生命周期](../../apps/host/tests/lifecycle.rs)和[版本](../../apps/ui/tests/version.rs)将启动程序，只做编译 |
| 工作区 Release 构建 | 通过 | 未调用安装包构建流程 |
| Clippy | 退出码 0，有 162 条不同警告 | 按主位置文件、行号、规则、消息去重。将所有主位置与 `git diff -U0 1e6a316` 对比，落在增改行的为 0。未将其余警告当成已修复 |
| Rustfmt | 新增 68 个 Rust 文件逐个通过。改动的 119 个既有文件中 40 个整文件仍有差异 | 本次仅整理相关段落。对照同版格式器，40 个文件在基线也都有差异。参数 `--edition 2024 --config skip_children=true --check` |

### 新增的隔离交互回归

[测试脚本](../../tools/test-todo-ui.ps1)的 `-Suite All` 在独立清单中启用 GPUI TestPlatform 和宿主 `ui-test-fixtures`，不改变常规应用构建的特性。`c5d8cbcc` 隔离外观与图源。若任一模块的筛选条件未命中通过项，脚本会报错。以下 145 项包括原有回归，按最终一次完整运行去重，每行可用对应的 `-Suite` 单独复查。

| 分组 | 通过 | 检查到的行为 |
|---|---:|---|
| [Todo](validation-text.md#离线验证) | 90 | 既有待办回归、时间依据、重复设置与预演。 |
| [Search](validation-desktop.md#本地搜索离屏交互回归) | 8 | 附件选择、试填、重复键和数字原文。修复长按 Space 或 Esc 连续退出。 |
| [Shortcuts](validation-desktop.md#shortcuts-ui) | 3 | 同键菜单、键盘定位。冲突消失再出现时旧菜单不会自动重开。 |
| [Clipboard](validation-text.md#剪贴板生产视图复验) | 10 | 两条文字比较、选区与时间。修复窄面板切换毫秒后原文首行被裁切。 |
| [Review](validation-text.md#review-ui) | 3 | 忽略和编辑前后复核。修复鼠标松开前换入新译文也被忽略的问题。 |
| [Gallery](validation-gallery.md#gallery-ui) | 15 | 取消、取色、拼图、关联清单与排除。修复翻组漏看首行、双击跳组、Esc 失效。 |
| [Inspection · 单图](validation-native.md#r02) | 3 | 识别草稿、换版与取消。迟到结果不覆盖下一张。 |
| [Inspection · 分页](validation-gallery.md#pdf-ui) | 6 | 修复双击翻两页和焦点丢失，逐次校验连续微调。 |
| [QR](validation-native.md#r03) | 3 | 多码位置、继续扫描、键盘选择和敏感内容折叠。 |
| [Recording](validation-native.md#v07) | 4 | 联合检测、取消、撤销、剪辑章节与原片标记。 |

合并过程中曾有一轮 142 项中 138 项通过、4 项分页失败。修复并补齐图库及微调后，共 145 项通过。此处只检查离屏交互以及可控的模拟回执。测试没有替用户完成删除、复制、对外发送、真实 Windows 拖放或系统键位注册。

`afd06e96` 的[验收样本页](samples.html)另用离线浏览器验证，未计入上述测试数。在 320、360、768、1280 和 1440 像素宽度组合明暗配色，逐项检查 28 个编号、键盘顺序、筛选后焦点、完整导出、两个同名 JSON 的原始字面量和 84 行长图的末行。三个二维码的 232 × 232 像素、静区和 21 × 21 矩阵均与 Rust 合成样本对应。未发现页面外发请求。记录只保留在当前页面中，关闭或刷新前需要下载。

### 关键反例和测量

- **R01**　同一组已识别文字，改变首格边界共 12,600 组。基线 9,720 组会丢值。修复后全部保留六个值，9,720 组可回查。这里隔离了组表算法，真实 OCR 漏字仍需看原图。详见[组表、导出和回看](validation-native.md#r01)。
- **V07**　八秒静止画面中插入 100 毫秒提示音，联合检测只建议移除 `[180,2820)` 和 `[3280,7820)` 毫秒。全选后保留 820 毫秒，撤销回到八秒。标记和效果另测。[合成音视频及编辑会话](validation-native.md#v07)
- **P01**　24 批各 2,000 行，96 字符路径的原始缓存对象容量由 19,010,040 降至 1,584,170 字节。包含向量和字符串容量，不含进程、界面及外部索引。[测量方法与更多规模](validation-desktop.md#p01-合成容量复核)
- **P02**　4K 合成 RGB 图完整解码中位数从 13.564 降至 8.651 毫秒。混合透明 RGBA 的 P95 从 50.127 到 50.230 毫秒，未显示尾部提速。普通图可以中途取消，兼容解码路径有延迟。[逐像素比对与成对结果](validation-gallery.md#p02-bench)
- **T01、T02**　重复时刻可以回看多处原句，午夜和默认日末分别标注。人工修改后原证据失效。核对以翻译实际发送文字为准，15 变 150、温度正负号或变量次数改变会提示。规则不能证明任务归属或翻译语义。[覆盖范围和失败处理](validation-text.md#明确限制)

### 复现命令

在仓库根目录执行。使用已准备的依赖和独立临时目录，普通构建不需要从线上取包。GPUI 的附加依赖、目标目录和测试特性见[可选环境](validation-text.md#可选-gpui-环境)。本轮没有运行无筛选的 `cargo test --workspace`，以免启动实际进程。

```powershell
cargo check --offline --locked --workspace --all-targets
cargo test --offline --locked --workspace --lib --bins --no-fail-fast
cargo test --offline --locked --workspace --lib --bins --no-fail-fast --release
cargo test --offline --locked --workspace --no-run
cargo test --offline --locked --workspace --doc
cargo build --offline --locked --workspace --release
cargo clippy --offline --locked --workspace --all-targets --no-deps --message-format=json
.\tools\test-todo-ui.ps1 -Suite All
```

[FFmpeg 的合成片源与环境](../experience-20261226/recording-evidence.md)沿用 160 × 90、30 帧、4 秒的编号测试图。下列示例在仓库内创建新目录，不使用历史素材。完成后仅清理本次产生的样本。

```powershell
$qa = New-Item -ItemType Directory -Path ('.tmp-recheck-' + [guid]::NewGuid().ToString('N'))
$env:HIGHLIGHTER_TEST_FFMPEG = (Get-Command ffmpeg.exe).Source
$env:HN_NUMBERED_CLIP = Join-Path $qa.FullName 'numbered.mp4'
& $env:HIGHLIGHTER_TEST_FFMPEG -hide_banner -loglevel error -nostdin -n -f lavfi -i 'testsrc=size=160x90:rate=30:duration=4' -vf "drawtext=fontfile='C\:/Windows/Fonts/arial.ttf':text='%{n}':x=5:y=5:fontsize=18" -c:v libx264 -pix_fmt yuv420p $env:HN_NUMBERED_CLIP
cargo test --release --locked --offline -p highlighter-host --lib -- recording::projects:: recording::encoder:: recording::publication:: --ignored --nocapture --test-threads=1
cargo test --release --locked --offline -p highlighter-native --bin highlighter-native -- home::recording::steps:: --ignored --nocapture --test-threads=1
```

<a id="交付前及实机复验"></a>
## 安装与实机复验

1. 升级前先保存标注、白板、长图和草稿并结束录制。安装包未签名，可手选安装目录。用户自行安装后，在「设置 → 关于与更新」核对构建号 `20261227.1856.00009`。
2. [离线样本](samples.html)可直接在浏览器打开。优先测表格保值、JSON 原文、复制中文文件、误剪保护和长图切口，再测混合缩放、负坐标、窗口失焦和输入法。以用户看到的实际版本和结果为准。实测结果、复现步骤与新的问题另记，避免把旧包症状当成本轮回归。
3. 只对测试副本做移除、改名、清理与同名覆盖。附件名称试填只检查同组和规则，不访问目标文件夹。交付前重核文件，目标拿到路径后仍可能改变。系统剪贴板在清空之后若写入失败，旧内容不保证恢复。
4. 截图手动清理可排除关联记录。未保存的草稿、自动保留策略及单独清理旧版本不在这项检查内。图库和待办没有跨库事务。导出保护只覆盖当前受管图库，旧库和备份应另选文件名。已有同名文件从最后核对到系统改名仍有短暂竞争窗口。[图库限制和复验](validation-gallery.md#r04)
5. 新增操作可按需退出。单图识字在确认替换前保留旧索引。分页可退回整图一页，拼图移除不删除原图。剪辑批量移除可单次撤销。试用中若发现附件不一致、丢值、错误覆盖或错误移除，立即停止该操作，保留源文件和可复现的脱敏例子，优先修复。普通导出和退回旧程序不能恢复外部已被覆盖的数据。
