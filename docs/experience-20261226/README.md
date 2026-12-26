# Highlighter Native 下一轮优化建议

2026-12-26 · Windows 11 x64 · Rust / GPUI / Win32 · [离线实验和复核方法](evidence.md) · [五批开发计划与实施台账](development-plan.md#status)

> 本文保留开发前的调研结论，源码行号以 `ecf0890f27b5` 为准。21 项均已按[五批计划](development-plan.md)纳入 [0.9.4.2 安装包](../progress.md#experience-setup-20261226)。当前源码、离线结果和待确认项见[联合验证与逐项验收](validation.md)。

**下一版建议先保护用户已经做完的工作。** 长截图可能拼入其他窗口的内容，录音中断可能丢掉已写入的片段，退出或切换显示器时也可能丢失尚未保存的编辑。托盘恢复失败时应能重试。日常体验优先考虑选错屏直接切换、固定常用截图工具和方向键微移贴图。

## 判断依据

- **版本**　[调研时的交付记录](../progress.md#experience-setup-20261225)中的 0.9.4.1 对应 `20261225.1806.00001`，制包源码 `6a78724613df`。本次检查 `main` 的 `ecf0890f27b5`。两者间仅有五个文档或测量文件变化。这里讨论源码和合成输入，没有运行安装版，尚未得到用户实机确认。
- **假设**　以用户经常在单屏、笔记本和外接屏之间切换，依赖截图、划词与剪贴板为设计场景。优先防丢失和误带其他内容，随后减少高频操作步骤。没有用户频率统计，新的实机反馈可改变顺序。
- **去重**　已核对 [12 月 24 日计划](../experience-20261224/development-plan.md#status)和 [0.9.4 计划](../experience-20261225/development-plan.md)。已有立即截图开关、按点击位置弹菜单、单张手动穿透与编号找回、精简栏、同区重截、双图对比、长图撤回、按应用临时暂停划词、剪贴板筛选、局部 TSV 和录屏步骤导出。下文只列仍有差距的部分。
- **证据**　“隔离复现”使用当前源码中的指定函数和合成输入。“源码”表示能从控制流说明风险或功能边界。“试验”表示方案尚需验证。外部链接只证明对应项目的做法，改法、成本和验收目标是本次判断。
- **成本**　小型改动约 0.5 至 1 人日，中型约 2 至 4 人日，大型约 5 人日以上。估算涵盖单人实现和定向离线回归，未计真实设备适配、安装验证和发布。以下 21 项为调研建议，本轮未改动产品代码。

## 优先级速查

| 顺序 | 对用户的影响 | 建议范围 | 先看什么 |
|---|---|---|---|
| 第一批 | 截错内容、丢掉录音或未提交编辑、托盘消失后找不到入口 | [A1–A5](#protect) | 长图和音轨有隔离反例。退出、显示变化和托盘需补故障场景 |
| 第二批 | 选错屏要重来，常用动作藏在更多里，搜索返回旧文件 | [B1–B5](#daily) | B5 已隔离复现。B1、B2、B3 可分别交付 |
| 第三批 | 发送、导出、删除的范围比想要的大，自动划词反复打扰 | [C1–C4](#scope) | 先让用户看清范围，再按确认时的对象执行 |
| 独立验证 | 稀疏搜索慢，录制资源和导出失败难判断 | [D1–D4](#performance) | D2 可独立修，D1、D3 先量收益再决定是否改动 |
| 需求明确再做 | 像素变化、窗口声音和多张贴图的专门工作流 | [E1–E3](#new) | 复用原有页面和菜单，避免新增常驻任务 |

<a id="protect"></a>
## 第一批　保住工作内容和入口

### A1　长图检测遮挡，暂停在最后一条可靠接缝　｜　隔离复现 · 中

**场景**　网页向下滚动时，通知刚好盖住新露出的底部。现有[采集逻辑](../../apps/host/src/surface/long/worker.rs#L80-L130)读取屏幕矩形，[匹配](../../apps/host/src/surface/long/matcher.rs#L139-L164)主要判断重叠区，[写入](../../apps/host/src/surface/long/worker.rs#L151-L180)取的是新条带。[主窗重新显示](../../apps/host/src/surface/long.rs#L137-L156)和[显示器变化](../../apps/host/src/surface/long.rs#L559-L565)已有暂停保护。

[四向合成试验](evidence.md#strip)中，滚动 90 像素，只有新增区域被改动。向上、下、左、右的对照组和遮挡组都得到 100 分，遮挡组各有 **7,200 个错误像素进入合成图**。调高阈值无法区分这两组。

[ShareX 在选择时保留窗口和矩形](https://github.com/ShareX/ShareX/blob/e3a522710a10574b0ca8756d7400a88b720b9cec/ShareX.ScreenCaptureLib/ScrollingCaptureManager.cs#L304-L320)。建议复用本项目[重截前后的来源核验](../../apps/host/src/surface/pin/compare.rs#L157-L174)，在开始时绑定可确定的来源窗口、进程、区域与显示布局。每帧读取前后核对源窗上方与选区相交的可见窗口。[现有窗口枚举](../../apps/host/src/surface/pin/compare/identity.rs#L105-L159)只接收一个排除句柄，需改成只忽略本次的[长图面板与覆盖层](../../apps/host/src/surface/long.rs#L617-L658)，其他贴图仍算遮挡。发现覆盖、换窗或移动时，丢弃该帧，提示“选区被遮挡，已暂停”。初始范围跨多个窗口时，保留明确标注的手动框选方式，明确提醒用户检查遮挡。

**验收**　遮挡出现与消失、切窗、源窗关闭、同进程换窗口、合法滚动分别验证。拒收帧不改动接缝、撤回点、裁剪和匹配基准。恢复时复核来源。核验只在采集中运行，记录额外耗时与误暂停次数。网页自身弹层和检查间隙的瞬时变化仍需人工预览。

### A2　录音线程中断后，保留中断前的片段　｜　隔离复现 · 中

[已进入录制状态后才启动分轨](../../apps/host/src/recording.rs#L1314-L1362)。音轨线程即使写过有效数据，只要最终报错，[停止时就会尝试删除对应 WAV](../../apps/host/src/recording.rs#L1512-L1522)。后续发布只收到[成功轨掩码](../../apps/host/src/recording.rs#L1623-L1627)。这与混音失败时已能保住视频、降级单轨的逻辑分属不同阶段。

[模拟错误试验](evidence.md#wav)中，一段 96,000 字节的合成 PCM 能用现有逻辑修复副本，却在报错路径被移除。另一个少 1 字节的样本也能通过头部修复，说明还必须检查采样帧是否完整。

借鉴 [OBS 的 WASAPI 断连处理](https://github.com/obsproject/obs-studio/blob/32.0.4/plugins/win-wasapi/win-wasapi.cpp#L1111-L1141)，每轨报告启动、异常和终止，控制条在收到失败后尽快显示“麦克风已中断，系统声仍在录”。沿用[修复副本](../../apps/host/src/recording/recovery.rs#L102-L181)，先核对本次会话、格式、采样对齐和有效时长。将合格片段标为“部分音轨，截止至 …”，供用户恢复。禁止无提示切换麦克风或把不完整音轨混入成品。

**验收**　分别注入首包失败、10 秒后断连、手动静音、暂停与主动丢弃。目标为线程报告故障后 1 秒内标出受影响音轨，其他轨和视频继续，恢复不重复发布。只有空头或损坏数据时不宣称可用。主动丢弃仍按原语义清理。

### A3　主动退出和更新检查未输出的长图及新标注　｜　源码 · 中

[退出汇总](../../apps/host/src/surface/drafts.rs#L13-L45)已覆盖历史编辑、文档和译文等状态。其中长图只检查[正在保存](../../apps/host/src/surface/long/worker.rs#L14-L30)，[没有重编会话的普通画布](../../apps/host/src/surface/reannotate.rs#L386-L394)直接返回未修改。暂停后已拼接多段、刚画过箭头的普通截图或白板，可能未计入退出提示。

[Greenshot 按修改状态筛选并回到首个受影响标签页](https://github.com/greenshot/greenshot/blob/c51715c05ec7c0496ef89347b86664a077272f25/src/Greenshot.Editor/Forms/ImageEditorForm.cs#L1089-L1152)。建议维护“本次修改”和“最近成功输出”两个版本标识，加入原有[主动退出](../../apps/host/src/setup_exit.rs#L64-L105)与[安装检查](../../apps/host/src/setup_exit.rs#L113-L151)。有未交付内容时允许返回，更新暂缓。只传数量，不写私密草稿。长图[显示变化时已暂停](../../apps/host/src/surface/long.rs#L559-L565)，此项针对主动退出和安装更新。

**验收**　暂停长图、未输出标注、输出后再改、保存失败均提示。空选区、未改贴图和已成功输出且未再编辑的普通截图、白板或长图不重复打扰。历史编辑另存 PNG 仍不等于保存修订。Esc 明确取消仍有效。“本次不存历史”不产生新增历史或自动恢复副本。

### A4　改变分辨率或 DPI 时保留独立编辑　｜　源码 · 中至大

[历史编辑器正常关闭](../../apps/host/src/surface.rs#L1502-L1511)有确认。[显示变化](../../apps/host/src/surface.rs#L1710-L1726)走另一条路径。普通历史重编和贴图重标用独立画布，[非贴图画布不能迁移时直接销毁](../../apps/host/src/surface/placement.rs#L131-L193)。[窗口位置约束](../../apps/host/src/surface/placement.rs#L255-L280)也可能先移除会话。可能丢掉的是**本次未提交的修改**。此分支不删除既有历史。原贴图仍有效时，[会尝试恢复](../../apps/host/src/surface/reannotate.rs#L767-L776)。

参考 [PowerToys FancyZones 重建工作区](https://github.com/microsoft/PowerToys/blob/04e73d74362cb7e5d15747b53399ef3865b4a704/src/modules/fancyzones/FancyZonesLib/FancyZones.cpp#L1145-L1159)。把脱离实时桌面坐标的[重编会话](../../apps/host/src/surface/reannotate.rs#L291-L307)保留在内存，按新工作区重建显示和命中范围。迁移失败时允许另存合成图或主动放弃。实时桌面选区仍立即失效，屏幕变化前排队的 Enter、复制、发送不能继续执行。

**验收**　有未保存笔迹时切换 125% 和 150%、移除负坐标副屏、改变分辨率。对照新旧画面和撤销栈，确认无误复制、无原贴图覆盖、无隐式落盘。显示消息和窗口实操另验。

### A5　托盘恢复失败后可重试、可找回主窗　｜　源码 · 小至中

[启动注册失败会打开主窗](../../apps/host/src/lib.rs#L856-L871)，但收到 `TaskbarCreated` 后[重加图标的结果未记录](../../apps/host/src/lib.rs#L631-L636)，[关闭主窗时依据的是显示偏好](../../apps/host/src/lib.rs#L566-L587)。偏好为开与系统成功接收图标可能不一致。[手动开关](../../apps/host/src/home.rs#L490-L513)已有单独错误处理。

[PowerToys 记录图标创建结果](https://github.com/microsoft/PowerToys/blob/04e73d74362cb7e5d15747b53399ef3865b4a704/src/runner/tray_icon.cpp#L429-L433)，[后续窗口事件能触发补注册](https://github.com/microsoft/PowerToys/blob/04e73d74362cb7e5d15747b53399ef3865b4a704/src/runner/tray_icon.cpp#L269-L275)。建议将“想显示”和“注册成功”分开，先确认图标是否仍在，再按短延时有限重试。重复消息合并，成功、关闭托盘或退出即取消。恢复失败时在主窗提供“重试”，确保再次启动能找回主窗，不抢正在录制或演示的前台。

**验收**　模拟连续两次失败后成功、图标其实仍在、永久失败、中途关闭托盘。无重复图标、无常驻轮询。保留[单击与双击互斥、右键和键盘定位](../../apps/host/src/tray.rs#L185-L233)，在负坐标副屏分别复核。

<a id="daily"></a>
## 第二批　减少高频操作中的重复动作

### B1　选错屏时直接切换，面板复用时也跟随本次唤起　｜　源码 · 中

[普通截图](../../apps/host/src/surface.rs#L1881-L1927)首次按目标点取一块屏幕，再触发只会置前已有画布。参考 [Flameshot 的键盘选屏](https://github.com/flameshot-org/flameshot/blob/51c4157ea1adb33bd82bc65704fb2ffa63443980/src/utils/screengrabber.cpp#L611-L640)，仅在普通截图尚未框选时显示屏号和分辨率，Tab 循环、数字直选、Esc 取消。选定后释放旧遮罩，再抓新屏。单屏不加步骤，不缓存所有屏幕，不把预设复制、保存、翻译或录制动作带到另一屏。

[本地搜索首次定位](../../apps/ui/src/local_search.rs#L142-L198)跟随[当前光标](../../apps/ui/src/home.rs#L7-L17)，[一分钟内复用窗口](../../apps/ui/src/local_search.rs#L366-L403)时走 `SWP_NOMOVE`，宿主[仅发送唤起消息](../../apps/host/src/local_search.rs#L1441-L1456)。借鉴 [PowerToys Run 的显示器定位策略](https://github.com/MicrosoftDocs/windows-dev-docs/blob/b71781ecae073a85f8ed9bc032f6f23e9433e5c6/hub/powertoys/run.md#L59-L61)，复用隐藏面板时按触发点重新限制到可见工作区。已在使用的主窗保留位置，离屏才移回。

**验收**　首屏 150%、左侧副屏 100%，从 A 屏关面板，移到 B 屏在回收前后分别唤起。两次均在 B 屏可见且可输入。截图切屏只留一个可操作遮罩。托盘右键仍在原点击位置。两部分可拆开实现。

### B2　精简截图栏可固定少量常用工具　｜　源码 · 中

[精简栏固定 7 项工具和 4 项输出](../../apps/host/src/surface/editor/toolbar.rs#L55-L61)。常做表格、马赛克或隐私涂抹的人仍要进“更多”。[划词工具栏](../../apps/ui/src/home/toolbar.rs#L270-L293)已经能管理顺序，两处配置要分开。

借鉴 [Flameshot 勾选按钮后保存列表](https://github.com/flameshot-org/flameshot/blob/51c4157ea1adb33bd82bc65704fb2ffa63443980/src/config/buttonlistview.cpp#L51-L76)。建议在“更多”给可选项提供“固定到首栏”，固定数量以 **2 个可替换位置**起步，满时明确让用户选择替换谁。完整栏、旧精简布局和恢复默认都保留。窄屏保留[各模式的原有输出组](../../apps/host/src/surface/editor/toolbar/mode.rs#L75-L88)和“更多”。重标保留“更新贴图”和“更新并复制”，其余工具按空间进入溢出菜单，禁止按使用次数自动换位。

**验收**　固定“表格”后普通宽度一次点击可达。宽窄屏、100% 至 200% 缩放、三语以及历史重编、贴图重标下，[布局和溢出菜单](../../apps/host/src/surface/editor/toolbar.rs#L292-L318)展开到最终命令后，每个可用动作恰好出现一次，按钮文字、热区和实际动作相符。网络操作的预览和确认保留。

### B3　方向键微移普通贴图　｜　源码 · 小

[方向键已有编辑职责](../../apps/host/src/surface.rs#L1596-L1618)，[选区微调会跳过贴图](../../apps/host/src/surface/precision.rs#L42-L56)。参考 [ShareX 按方向键移动 1 像素、按住 Shift 移动 10 像素](https://github.com/ShareX/ShareX/blob/e3a522710a10574b0ca8756d7400a88b720b9cec/ShareX.Tools/Tools/PinToScreen/PinToScreenWindow.axaml.cs#L331-L340)。仅让已聚焦、可交互、没有编辑子状态的普通贴图响应。

**验收**　跨屏移动后保持可拖动边缘、缩放倍率、原始重截区域和导出像素。新的移动逻辑不抢占文字编辑、识字、[长图滚动](../../apps/host/src/surface/long_view.rs#L511-L526)、重标、实时贴图和已穿透贴图的按键行为，不新增全局快捷键。

### B4　Ctrl+K 支持常用中文首字母　｜　源码 · 小

[命令检索](../../apps/ui/src/home/search.rs#L299-L405)已支持三语、别名、快捷键和多词匹配，主要用连续子串定位。参考 [Flow Launcher 的拼音映射和多音词覆盖](https://github.com/Flow-Launcher/Flow.Launcher/blob/603d3bfe99fae217e812324ee55d4979e8290afd/Flow.Launcher.Infrastructure/PinyinAlphabet.cs#L249-L275)。先为静态命令和设置添加少量人工别名，如 `jtls` 找截图历史、`jtb` 找剪贴板、`hcgj` 找划词工具。只在正常名称及旧别名未精确命中后参与排序。无需给用户文本、文件或历史建拼音库。

**验收**　测试 `jtls`、`jtb`、`hcgj`、`ocr`、真实快捷组合及重名命令。结果稳定，保留[输入法合成期间不触发检索](../../apps/ui/src/home.rs#L616-L626)。Enter 打开主要位置，Shift+Enter 仅在[有另一位置](../../apps/ui/src/home/search.rs#L272-L282)时切换。按键名检索可能直接定位改键。输入缩写不会直接执行命令或启动文件搜索。

### B5　文件新增、改名、删除后，搜索结果能刷新　｜　隔离复现 · 小至中

[查询缓存](../../apps/host/src/local_search.rs#L938-L1004)最多保留 [24 组](../../apps/host/src/local_search.rs#L85-L94)。同一实例仍在线并就绪时，[刷新连接状态](../../apps/host/src/local_search.rs#L875-L905)不一定清除旧结果。缓存键未包含索引版本或过期时间。模拟数据从 1 条增至 2 条、从 2 条删到 0 条后，[同词仍返回 1 条和 2 条](evidence.md#files)。

[EverythingToolbar 在查询条件改变时重建数据来源](https://github.com/srwi/EverythingToolbar/blob/d9995e8d5e6607d2132481b7b14bd22c428c3913/EverythingToolbar.App/Search/SearchSession.cs#L154-L188)，[该项目也有结果更新诉求](https://github.com/srwi/EverythingToolbar/issues/633)。现有[重新检查入口](../../apps/ui/src/local_search.rs#L733-L740)仅在未就绪或重试时出现。建议在面板内提供 F5 和可见刷新动作，明确绕过缓存。同一进程在[约 60 秒回收前](../../apps/ui/src/local_search.rs#L34)重新显示有查询词的隐藏面板时先展示上次结果，再按年龄决定是否重查，标出“更新中”。复用[单任务队列与版本检查](../../apps/ui/src/local_search/query.rs#L97-L156)。不常驻监听目录，也不对用户目录定时扫描。

**验收**　同实例新增、删除、改名和空结果转非空后，刷新必须向服务请求，[查询计划](../../apps/host/src/local_search.rs#L289-L307)若包含名称和路径两批则都跳过旧缓存。选中项按完整路径恢复，原条目消失时还需阻止 [Enter 默认启动首行](../../apps/ui/src/local_search.rs#L443-L450)，直到用户重新选择。连续改词和断线不允许旧回复覆盖新列表，隐藏后停止刷新。

<a id="scope"></a>
## 第三批　让发送、导出和清理范围符合选择

### C1　识字后先校对，首次只翻译勾选段落　｜　源码 · 中

当前[初次 OCR 翻译](../../apps/host/src/surface/ocr/translate.rs#L179-L201)从全部识别行按[既有长度和段落上限](../../apps/host/src/surface/ocr/paragraphs.rs#L417-L429)构建任务，[补译](../../apps/host/src/surface/ocr/translate.rs#L222-L245)才预先排除“不译”段。已有原图与段落联动、译文编辑和缺译重试。

[NimCap 允许先校对、再翻译选段](https://github.com/nimcap/nimcap-screenshot/blob/6927501c6cad8435fa1b031e62f55239ed5a8701/docs/UserGuide.en.md#L260-L269)。建议在识字结果增加“选段翻译”，让用户修改这一次要发的文字，显示段数、接收方和最终内容。保留明确的全文翻译操作和独立的图片发送确认。若后续加入 [gImageReader 式低置信提示](https://github.com/manisandro/gImageReader/blob/21242d6819a871b4a758d167450b56792cab8def/qt/src/hocr/HOCRProofReadWidget.cc#L520-L535)，需先扩展[当前识别输出](../../apps/ocr/src/main.rs#L118-L135)，没有分数的引擎不显示推算值。

**验收**　用上下夹着两段排除文本的样本，只勾中段。验证首次、[相邻上下文](../../apps/host/src/ai/ocr.rs#L199-L225)、拆批、自动重试、手动补译都没有排除内容。取消零请求，模型或选区变化后重新核对。不改原识别索引。

### C2　只把选中单元格导出为文本型 XLSX　｜　源码 · 小至中

现有[局部复制走 TSV](../../apps/host/src/table/preview.rs#L282-L307)，遇到疑似公式会提示改用文本型 XLSX，但[XLSX 入口明确导出整表](../../apps/host/src/table/preview.rs#L189-L192)。参考 [Text Grab 在识别后调整表格再输出的流程](https://github.com/TheJoeFin/Text-Grab/blob/2d1025e1a600bccf91f798c41be0abbc531fa186/README.md#L180-L192)，在此基础上增加“导出选区 XLSX”。复用[文本单元格写入](../../apps/host/src/table/xlsx.rs#L42-L62)，不再次识别。原来的整表导出仍独立可见。

**验收**　框选 B2:D8，导出 A1:C7。核对整个压缩包没有框外哨兵文本和公式节点，单元格为 `inlineStr`，`0012`、`=1+1` 保持文本。跨边界合并单元格不带入框外值，必要时先提示解除合并。

### C3　按筛选结果清理剪贴板　｜　源码 · 中

当前[可删单条](../../apps/ui/src/clipboard.rs#L1319-L1331)，也可[清空所有未置顶项](../../apps/ui/src/clipboard/history.rs#L823-L841)，界面[已警告会包括筛选外记录](../../apps/ui/src/clipboard/chrome.rs#L65-L66)。仍缺“只删按今天和来源筛出的普通记录”。

参考 CopyQ 的[选中集合](https://github.com/hluk/CopyQ/blob/d2f24b4082aa52955a8ee9cbe9b3ca0ef04d59ae/src/gui/clipboardbrowser.cpp#L1547-L1551)和[删除前复核](https://github.com/hluk/CopyQ/blob/d2f24b4082aa52955a8ee9cbe9b3ca0ef04d59ae/src/gui/clipboardbrowser.cpp#L706-L725)。筛选生效时提供“清理筛中 N 条”，区分匹配总数、将删除数和保留的置顶数。按[当前分类的全部结果](../../apps/ui/src/clipboard/history.rs#L704-L769)扣除置顶项，不能直接使用跨分类候选或当前一页。只有查找完整且无读取失败时才允许确认。全量操作保留单独入口和原确认。

**验收**　跨三页、同时有关键词和来源筛选时，按确认时的稳定 ID 和版本删除。只看图片时，保留同来源的文本。确认后新增、重新置顶、换库或改筛选不能扩大范围。若保存归档失败，必须明确说明哪些更改尚未持久化，不报全部清理成功。

### C4　记住哪些应用只用快捷键划词　｜　源码 · 中

[本次会话暂停](../../apps/host/src/tools/pause.rs#L95-L119)跟随活进程，退出应用后失效。参考 [Cherry Studio 的应用允许与排除名单](https://github.com/CherryHQ/cherry-studio/blob/80c3a86933434a80d24a979a53183e239af88be6/src/main/services/selection/SelectionService.ts#L476-L513)，保留托盘临时暂停，在设置里另外提供“此应用仅手动划词”。由用户确认完整应用路径和身份，不按窗口标题或可重复使用的进程号永久匹配。

**验收**　应用重启仍生效，同名不同路径不误判。沿用[手势入口](../../apps/host/src/tools/gesture.rs#L266-L285)，在 UIA、兼容复制和 Winc 取图之前阻止自动操作。规则更新时作废待执行请求，无法确认受限来源时保守跳过。低级钩子不查磁盘，手动触发仍要过原有密码框和来源检查。

<a id="performance"></a>
## 性能和录制　区分已经找到的限制与待测收益

### D1　剪贴板首次稀疏查询减少原文读取　｜　候选试验 · 中

[0.9.4 制包前的 5,000 条合成样本](../experience-20261225/clipboard-prefix.md#094-制包前复测)中，混合查询首批可用中位约 8.9 ms，只有最后一条匹配时约 1,264 ms，无匹配完整扫描约 1,273 ms。[延长已完成查询](../../apps/ui/src/clipboard/search.rs#L48-L73)可以受益，首次输入不同。

[UniClipboard 在较长查询上先缩小候选，再做子串复核](https://github.com/UniClipboard/UniClipboard/blob/23f843be795069bab24dbde1dee690caa14c12d5/internal/store/search.go#L293-L302)。本项目已有[单字符位图](../../apps/ui/src/clipboard/history/archive/records.rs#L65-L95)。我试算在其后增加有序相邻字符对。每条多 64 字节，5,000 条约多 312.5 KiB 原始数据。在既有稀疏样本上，待复核从 5,000 条变成 1 条。但在 2,048 字的高变化合成文本上仍有 4,732 条，字符对分散在不同位置时更会留下全部记录。[完整结果](evidence.md#clipboard)

**建议**　只进入可撤销的试验阶段。比较 32 和 64 字节两档，只考虑沿用[受保护的摘要](../../apps/ui/src/clipboard/history/archive/records.rs#L197-L247)。旧记录、摘要缺失、单字或饱和时走原路径，最终总用原有匹配规则确认。避免另外保留可读全文或启动后台索引。

**验收**　加上中英混排、控制字符、Σ/σ/ς、İ 的大小写扩展、文件路径、单字、长文本、损坏档案和前缀回删。与完整扫描逐条比对，漏查必须为零。记录读取原文次数、首次可选时间、完整计数、打开列表和新增一条的成本。建议的试验门槛为稀疏样本中位耗时下降至少 50%，混合首批和开窗 P95 回退均不超过 5%。这两个门槛尚未实测。

### D2　静音导出只检查用到的编码器　｜　源码 · 小

[当前预检](../../apps/host/src/recording/projects.rs#L1092-L1105)对 MP4 强制要求 AAC，对 WebM 强制要求 Vorbis。当[最终没有音轨时](../../apps/host/src/recording/projects.rs#L962-L974)，[实际命令走 `-an`](../../apps/host/src/recording/projects.rs#L1155-L1173)。[导出进程还丢弃了标准错误](../../apps/host/src/recording/projects.rs#L1210-L1218)。

建议先确定[本次音轨选择](../../apps/host/src/recording/tracks.rs#L59-L94)，再检查用到的视频、音频编码器和滤镜。借鉴 [ScreenToGif 读取 FFmpeg 错误](https://github.com/NickeManarin/ScreenToGif/blob/2.41.1/ScreenToGif/Util/EncodingManager.cs#L1704-L1730)，复用[本项目录制时的有界错误缓冲](../../apps/host/src/recording.rs#L1265-L1282)，只返回磁盘空间、目标文件冲突、缺组件等原因，不输出路径和标注原文。

**验收**　其他条件齐全但缺音频编码器时，明确无音轨的导出成功，有声导出准确提示缺项。音量设为零不等同于移除音轨，不绕过缺轨确认。取消后保留原片和已有文件。

### D3　先测慢编码器是否拖住取帧，再改缓冲　｜　源码与试验 · 中至大

[采集侧更新共享帧](../../apps/host/src/recording.rs#L1059-L1073)，[写入侧持有同一把锁进行高亮和管道写入](../../apps/host/src/recording.rs#L1431-L1476)。编码器消费慢时可能阻塞下一帧更新，未测出真实掉帧率。参考 [OBS 的帧缓存、锁范围与跳帧统计](https://github.com/obsproject/obs-studio/blob/32.0.4/libobs/media-io/video-io.c#L126-L183)。

**如何判断**　用合成帧和慢管道分别注入短暂阻塞、持续落后、暂停与停止，记录拿锁等待、写入耗时、帧龄、有效帧数和峰值私有内存。若锁等待确实占主导，改为锁内交换、锁外写入，先试双缓冲。3840×2160 BGRA 每多留一帧约 31.6 MiB。保留暂停时间过滤、静止画面复用和落后保护，不靠无限排队遮掩编码不足。

### D4　录制时提示空间，给收尾留余量　｜　源码 · 中

[合成失败时已有无声视频退路](../../apps/host/src/recording.rs#L1585-L1627)，[保留分轨](../../apps/host/src/recording/publication.rs#L378-L386)还可能使用另一块盘。借鉴 OBS 按[近期码率估时](https://github.com/obsproject/obs-studio/blob/32.0.4/frontend/widgets/OBSBasicStats.cpp#L437-L454)和[低空间时收尾](https://github.com/obsproject/obs-studio/blob/32.0.4/frontend/widgets/OBSBasic_Recording.cpp#L374-L407)，录制中按实际增长估计剩余时间，分别计算输出盘与分轨数据盘，同卷合并预算。避免直接套用固定阈值。

**验收**　用模拟容量测试同盘、异盘、未知、暂停、空间骤降与恢复。提示明确区分“成品空间不足”和“可能无法保留分轨”。估算不稳时不给精确分钟数，不单凭估算强行停录。仅录制期间低频采样。磁盘足够时仍要单独检查 [RIFF 长度限制](../../apps/host/src/recording/audio.rs#L201-L213)，本轮没有做长时录制。

<a id="new"></a>
## 三个值得保留的新增方向

| 优先尝试的场景 | 参考与本地落点 | 最小范围和验收 |
|---|---|---|
| **E1　同尺寸历史图逐处找差异** · 中至大 | [WinIMerge 分块比较](https://github.com/WinMerge/winimerge/blob/0b99a5269cb9063936f7ce7f68c44dea5dc371f5/src/WinIMergeLib/ImgDiffBuffer.hpp#L1731-L1758)和[逐处导航](https://github.com/WinMerge/winimerge/blob/0b99a5269cb9063936f7ce7f68c44dea5dc371f5/src/WinIMergeLib/ImgDiffBuffer.hpp#L1009-L1036)。现有[比较读取的是锁定成品](../../apps/host/src/surface/gallery/comparison.rs#L1-L38) | 只在同尺寸时提供“找不同”。沿用[白底合成](../../apps/host/src/surface/gallery/region.rs#L26-L38)逐行比较成品，以 16×16 块归并变化。单个可见像素变化可定位，透明区只改隐藏 RGB 不标记，不能用长边 1600 的概览判相同。切换版本取消旧任务，不读取底图，不同尺寸仍并排 |
| **E2　窗口录制可选仅目标应用声音** · 大 | [OBS 按进程树捕获](https://github.com/obsproject/obs-studio/blob/32.0.4/plugins/win-wasapi/win-wasapi.cpp#L675-L689)，[微软示例说明](https://learn.microsoft.com/en-us/samples/microsoft/windows-classic-samples/applicationloopbackaudio-sample/)。[当前界面已提醒会录入其他应用](../../apps/ui/src/home/recording.rs#L1635-L1641) | 明示会含子进程，不能承诺某个标签页独占。只在用户选择后启用，不支持或失联时不得自动回退到全系统混音。两进程分别发不同测试音，核对重启、进程号复用和失联 |
| **E3　临时编组参考贴图** · 中至大 | [NimCap 的会话内贴图组](https://github.com/nimcap/nimcap-screenshot/blob/6927501c6cad8435fa1b031e62f55239ed5a8701/docs/UserGuide.en.md#L178-L182)。已有[批量隐藏和恢复](../../apps/host/src/surface/pin.rs#L45-L80)及[单张拖动](../../apps/host/src/surface/placement.rs#L106-L129) | 只对用户选择的普通贴图联动移动。只保留会话内 ID 和相对位置，不复制位图或落盘。关闭一张不影响其余，跨屏仍可拖回。透明度、穿透、原区域与复制输出继续按单张处理 |

## 取舍与验证顺序

1. **若下一批只能选三件事**，先做 A1、A2 和 A3。前两项已有隔离反例，第三项能补上现有正常退出和升级流程中的遗漏。A4 与 A3 分开验证，不能把桌面选区安全失效改成无条件保留旧画面。若已有托盘入口异常的用户反馈，A5 优先。
2. **若优先改善日常手感**，先做 B1、B2、B3。B5 和 D2 可以独立评审。C1 与 C3 先固定用户选择的对象，再分别实现发送与删除，两者不共享历史内容。
3. **暂缓大改**。D1 还缺真正的端到端计时，D3 还缺锁等待数据。先沿用现有 OCR 预热选择和划词进程寿命，不凭合成局部数字调整常驻策略。E1–E3 不挤占前面的保护工作。
4. **保持范围**。保留手选安装目录、单屏与多屏、单张手动穿透、按需查看外设名称/类型/电量。没有新增独立 AI 对话页、独立翻译页、后台截图或外设轮询的建议。本次没有启动产品、安装、操作设备、调用真实模型或开展长时诊断。
