# 桌面工具里值得借的 9 个做法

2026-12-27 · Windows 11 x64 · [版本与交付范围](../progress.md#todo-transfer-setup-20261227) · 源码基线 `6a56739` · [总览](README.md)

**桌面新增功能首推本地搜索里的临时文件篮。** 搜一份合同、两张配图和一份表格，最后一次性拖到附件框。用户不用整理临时目录，程序也不用常驻一个新窗口。先核对剪贴板所有者与拖动取消的处理，再扩展到多选。

**现有体验最值得先修三处。** 文件复制存在剪贴板所有者风险，游戏模式下托盘文字可能仍提示单击截图，文件预览可能把截断的合法 JSON 说成无效。前两项来自源码和 API 对照，第三项有[合成复核](evidence.md#json)。这里没有安装或操作产品，也没有采集用户使用频率。

已回看 [12 月 24 日](../experience-20261224/README.md)、[25 日记录](../progress.md#experience-setup-20261225)与 [26 日](../experience-20261226/README.md)的改进。单击立即截图、按点击位置弹菜单、穿透编号找回、贴图编组、截图前切屏、按应用暂停、Space 预览和 Ctrl+K 搜快捷键均已存在。0.9.4.8 对应制包源码 `86f641d91a7b`，之后的原清单已完成分组仍属源码变化。以下内容均为调研建议。

## 22 个项目各借哪一点

样本按使用场景选取，含桌面小工具、浏览器扩展、终端工具及其底层组件。末列固定到核过文件内容的提交，方便逐行复核。说明文档用于了解功能，源码用于检查行为和移植限制。上游 issue 仅作为复验场景，不能证明 Highlighter 有同一故障。

| GitHub 项目 | 可核对的行为 | 对 Highlighter 的取舍 | 一手材料 |
| --- | --- | --- | --- |
| [microsoft/Windows-classic-samples](https://github.com/microsoft/Windows-classic-samples) | Windows 示例用调用者窗口打开剪贴板，再清空、写入、关闭。 | D01 核对所有者。示例传输文本，文件的格式另核。 | [写入示例](https://github.com/microsoft/Windows-classic-samples/blob/434f6002bdf9cf9829406c3ff2b33387982d6168/Samples/Win7Samples/winui/shell/appplatform/ChangeNotifyWatcher/LogWindow.h#L236-L251) |
| [1Password/arboard](https://github.com/1Password/arboard) | Rust 文件列表按各路径和终止符构造宽字符块，另行处理写失败。 | D01、D03 借数据布局。本项目需显式告知缺失项，不能悄悄少传。 | [文件列表实现](https://github.com/1Password/arboard/blob/9fec917c093bb361dd8a0e905823959b4a86558f/src/platform/windows.rs#L735-L800) |
| [HavenDV/H.NotifyIcon](https://github.com/HavenDV/H.NotifyIcon) | 通知区组件专门封装了把焦点交还图标的操作。 | D02 键盘打开后取消才考虑归还焦点。保留本应用的图标标识方式。 | [焦点 API](https://github.com/HavenDV/H.NotifyIcon/blob/562b68679e96c6652806ecc11fb1a3f97bbdaa59/src/libs/H.NotifyIcon/Interop/TrayIconMethods.cs#L388-L411) |
| [File-New-Project/EarTrumpet](https://github.com/File-New-Project/EarTrumpet) | 音量工具区分键盘激活与上下文菜单消息。 | D02 检查键盘、鼠标能分别完成选图和取消。 | [消息分派](https://github.com/File-New-Project/EarTrumpet/blob/cbb786862c25755b5fbbde574dd2423494583a8f/EarTrumpet/UI/Helpers/ShellNotifyIcon.cs#L181-L201) |
| [xanderfrangos/twinkle-tray](https://github.com/xanderfrangos/twinkle-tray) | 亮度工具只在有可用项时添加配置子菜单，悬停文字随状态更新。 | D02 据此收拢动态列表，D05 仅暂停指定行为。无设备控制。 | [动态菜单与提示](https://github.com/xanderfrangos/twinkle-tray/blob/4498f927ecc0b67971ea97821b78026544e129a9/src/electron.js#L4832-L4895) |
| [lartpang/FileShelf](https://github.com/lartpang/FileShelf) | 拖动计数把手可带出整批路径。拖出前检查缺失和变化，内部重排另作处理。 | D03 借计数把手和版本核对，只允许复制，取消后还在。 | [整批拖出](https://github.com/lartpang/FileShelf/blob/333974a96f348b1dc807d7bc915bb7e07bb6960e/src/FileShelf.Win/MainWindow.xaml.cs#L1066-L1178) |
| [junegunn/fzf](https://github.com/junegunn/fzf) | 终端筛选器保留勾选序号，输出前按该序号排序。 | D03 收集顺序独立于当前排序、翻页和过滤。 | [顺序恢复](https://github.com/junegunn/fzf/blob/ae162b02e8e309801f8ba8e57b8fd3f3f7412e0e/src/terminal.go#L2394-L2403) |
| [sxyazi/yazi](https://github.com/sxyazi/yazi) | 终端文件管理器支持跨目录选择和滚动预览。 | D03 换搜索词也保留已选文件，D06 只在当前预览内定位。 | [跨目录选择](https://github.com/sxyazi/yazi/blob/e6de69750c878d626c079f191f30904db95efff2/README.md#L23-L26) |
| [aldrd/DragThrough](https://github.com/aldrd/DragThrough) | 文件拖动中暂时让资源管理器让出遮挡的目标。 | D03 提醒测试搜索面板失焦时的拖放。只处理自家面板，保留外部窗口原状。 | [交互说明](https://github.com/aldrd/DragThrough/blob/feb32cfc878982e7b892b13adee63194bb9c9497/README.md#L31-L37) |
| [kangyu-california/PersistentWindows](https://github.com/kangyu-california/PersistentWindows) | 按显示器布局记录与恢复窗口，并支持手工保留内存快照。 | D04 只记一张贴图上一次的位置，不记录桌面历史。 | [窗口快照](https://github.com/kangyu-california/PersistentWindows/blob/fe7d68dc80cda3d9d5a04d29bd33dba27216bae4/README.md#L16-L24) |
| [rxhanson/Rectangle](https://github.com/rxhanson/Rectangle) | macOS 的窗口边缘移动可独立于缩放，也有跨显示器操作。 | D04 保持贴图像素尺寸，指定屏幕，避免来回试方向。 | [移动语义](https://github.com/rxhanson/Rectangle/blob/79a922da41a8ecb19c5844591e19cdd90a9fb67c/README.md#L110-L115) |
| [RamonUnch/AltSnap](https://github.com/RamonUnch/AltSnap) | Alt 配合窗口任意位置可拖移，项目也说明了放弃全局注入方案的原因。 | D04 保留现有整图拖动。新增入口帮助够不到目标屏的场景。 | [移动与取舍](https://github.com/RamonUnch/AltSnap/blob/43f2ad69dfb4cb5dc4eb69a368f60792d15d628b/README.md#L12-L20) |
| [hovancik/stretchly](https://github.com/hovancik/stretchly) | 休息提示工具在托盘提供一段时间、到早晨和不限时三种暂停。 | D05 定时暂停独立于永久设置，并列出何时恢复。 | [暂停菜单](https://github.com/hovancik/stretchly/blob/7b93fcdc3cb31ad947cfc61de3a3dda28f77a081/README.md#L154-L164) |
| [QL-Win/QuickLook](https://github.com/QL-Win/QuickLook) | 预览器在自家可编辑输入框获焦时避让按键。 | D06 查找框中保留空格，禁止误开文件。 | [按键优先级](https://github.com/QL-Win/QuickLook/blob/ec269de31438a127cddd52caf1e247dc10118f8b/QuickLook/KeystrokeDispatcher.cs#L85-L97) |
| [sharkdp/bat](https://github.com/sharkdp/bat) | 命令行文件查看器可按行范围显示内容，也支持高亮指定行。 | D06 先说明实际查找范围，再跳相邻命中。 | [高亮](https://github.com/sharkdp/bat/blob/902b7eb37fd4b14d9820d7aa46dceb53f447d419/doc/long-help.txt#L47-L53) · [按行限界](https://github.com/sharkdp/bat/blob/902b7eb37fd4b14d9820d7aa46dceb53f447d419/doc/long-help.txt#L219-L228) |
| [rvaiya/warpd](https://github.com/rvaiya/warpd) | 键盘控制鼠标的小工具按标签前缀筛选并重绘候选。 | D07 只标本窗口当前可用工具，不移动系统指针。 | [候选过滤](https://github.com/rvaiya/warpd/blob/01650eabf70846deed057a77ada3c0bbb6d97d6e/src/hint.c#L17-L29) |
| [philc/vimium](https://github.com/philc/vimium) | 浏览器扩展在显式模式下给可点目标加短标签。 | D07 工具聚焦和实际执行分开，送出数据仍走确认。 | [提示设计](https://github.com/philc/vimium/blob/e66c09c256da535eab0f292ac92a733d80ce68c1/content_scripts/link_hints.js#L1-L13) |
| [folke/which-key.nvim](https://github.com/folke/which-key.nvim) | 编辑器快捷键助手按输入模式给操作提示，显示延迟单独管理。 | D07 提示随截图、重标等模式改变。避免常驻新栏。 | [模式与提示](https://github.com/folke/which-key.nvim/blob/3aab2147e74890957785941f0c1ad87d0a44c15a/README.md#L3-L22) |
| [kando-menu/kando](https://github.com/kando-menu/kando) | 桌面环形菜单同时面向鼠标、手写笔、触摸、手柄和键盘。 | D07 借多种输入路径。暂缓环形布局，避免改变原有工具位置。 | [输入方式](https://github.com/kando-menu/kando/blob/b97467f13a14e21c335b53f070e73ab43c3176c1/README.md#L23-L28) |
| [microsoft/vscode](https://github.com/microsoft/vscode) | 快捷键编辑器可以从当前绑定找出使用相同组合键的其他命令。 | D08 筛出重复项和不可用项，不必重新录键。 | [同键查询](https://github.com/microsoft/vscode/blob/dc8a5bd88b01231e5f400c2d6e9b15b80ba60e62/src/vs/workbench/contrib/preferences/browser/keybindingsEditor.ts#L805-L812) |
| [aardio/ImTip](https://github.com/aardio/ImTip) | 输入位置改变时，用少量符号提示键盘和输入法状态。 | D09 只提示本应用正在选字，尽量靠近已有提交提示。 | [输入提示](https://github.com/aardio/ImTip/blob/b5ab5aa76950316e841c55bc0f9d67fa451cc3e1/README.md#L40-L52) |
| [crencirs/language-indicator](https://github.com/crencirs/language-indicator) | 输入法工具公开说明控制台、权限与插入点定位会影响状态判定。 | D09 识别不可靠时省略，不推断用户的系统输入模式。 | [已知限制](https://github.com/crencirs/language-indicator/blob/b9cfa01f487d409b4113c440e5ae292a18e48f96/README.md#L263-L273) |

## 先后顺序

| 阶段 | 事项 | 选择理由 |
| --- | --- | --- |
| 先处理 | [D01](#d01) 文件复制、[D02](#d02) 托盘状态与键盘取消、[D06](#d06) 预览保真 | 现有路径已有具体证据。可分别核验，避免把修复绑在新功能上 |
| 先试用 | [D03](#d03) 跨查询收集文件、[D07](#d07) 截图栏键盘导航、[D02](#d02) 收拢穿透项 | 无新常驻入口，可直接比较手数和误触 |
| 按反馈扩展 | [D04](#d04) 贴图换屏、[D05](#d05) 计时暂停、[D08](#d08) 快捷键问题筛选、[D06](#d06) 预览内查找 | 先确认需求频率，分别留有原操作入口 |
| 小范围试验 | [D09](#d09) 选字提示 | 仅在现有提示不足时保留 |

S 和 M 分别表示可局部修改、需要多个状态或组件协作。验收条目是建议后续执行的场景。

<a id="d01"></a>

### D01 让「复制文件」使用搜索面板本身的窗口句柄

**S · [静态风险](evidence.md#file) · 建议先核查。** 搜索结果的[复制文件与复制路径](../../apps/ui/src/local_search.rs#L344-L368)走两条路径。[文件复制](../../apps/ui/src/file_drag.rs#L200-L255)用 `OpenClipboard(null_mut())`，随后 `EmptyClipboard`，再写格式 15。微软对 [OpenClipboard](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-openclipboard) 和 [SetClipboardData](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setclipboarddata) 的说明都指出，该组合会把所有者设为空，后续写入可能失败。若清空已成功，旧内容也可能丢失。[截图写入](../../apps/host/src/surface/dib.rs#L568-L581)本就传了窗口句柄，本发现不能解释以往首次截图反馈。

**落点。** 点击时记住搜索面板句柄和序列号，先准备完整数据，再参照已有的 [`outgoing::clipboard`](../../apps/ui/src/clipboard/outgoing.rs#L13-L66) 核对前台、打开者和序列号。用同一套[文件列表编码](../../apps/ui/src/clipboard/formats.rs#L408-L431)服务复制及拖出，可通过窄接口复用当前私有模块。路径文字目前写完即提示成功，可一起切换到能返回错误的文字写入路径。失败应提示重试，清空后写失败不能承诺原内容仍在，不留旧剪贴板副本。

**验收。** 先用替身模拟空句柄、失焦、剪贴板忙、序列号从 0 变为 1、格式查询失败、清空失败和设置失败，前置核验失败时清空次数应为 0。再由用户用合成文件验证首次复制、中文及含空格路径、资源管理器粘贴和取消拖动。测试不用已有历史。正常复制的文件或路径仍可能按[收录设置](../../apps/ui/src/clipboard/native.rs#L922-L968)进入历史。

**初始状态。** 已有输出工具仅比较前后序号，两个零无法独立证明剪贴板可用。建议复用[平台初始状态核验](../../crates/platform-win/src/clipboard.rs#L19-L54)，仅当序号为零、无所有者、成功确认格式数为零且清空前复核不变时接受这种初态。保留[登录后第一次复制的情形](../progress.md#capture-first-copy-20261227)，不能一概拒绝零。

<a id="d02"></a>

### D02 托盘说清当前动作，穿透贴图再多也找得到主窗

**M · 先修提示和焦点，再试分层。** [`set_tip`](../../apps/host/src/lib.rs#L492-L514)只看热键、长测和立即截图状态。[`Click::release` 与 `double`](../../apps/host/src/tray.rs#L23-L48)会按[游戏模式](../../apps/host/src/tray.rs#L198-L238)抑制截图并保留双击打开主窗。实际行为和悬停文案有可能不同。另一方面，[托盘组装](../../apps/host/src/lib.rs#L318-L442)把每张穿透贴图放在顶层，逐项增加菜单高度。「打开主界面」在动态区下方。

**建议交互。**

- 开始或切换游戏模式时，托盘明确提示「游戏模式 · 双击打开主界面」。恢复时按实际设置还原。状态改变、Explorer 重启、切换语言时共用相同判断，保持单击时序和菜单锚点。
- 先用 3 张作为试验阈值。1–3 张保留现有直接入口，4 张起收为「退出单张穿透（4）」子菜单，保留编号、尺寸和悬停描边。「退出全部贴图穿透」、主窗与录屏停止命令始终能在顶层找到。8 张时顶层少 7 行，这是按菜单结构推算的差值。
- [`locate::Menu::target`](../../apps/host/src/surface/pin/locate.rs#L47-L95)目前只接受登记的菜单句柄。改分层时明确绑定实际承载命令的菜单，区分 [`WM_MENUSELECT`](https://learn.microsoft.com/en-us/windows/win32/menurc/wm-menuselect) 的弹出项索引、命令号和关闭信号。执行时复核[窗口和贴图编号](../../apps/host/src/surface/pin/recovery.rs#L117-L153)，隐藏贴图不能因悬停而显示。
- 键盘打开菜单再按 Esc 取消时，按 [`NIM_SETFOCUS` 的约定](https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shell_notifyiconw)验证焦点能回到通知区。已选择打开主窗、切走应用或点击别处时，不强拉焦点。[EarTrumpet 的副屏反馈](https://github.com/File-New-Project/EarTrumpet/issues/446)说明还值得检查菜单意外关闭，第三方托盘复制工具不列为首版依赖。

**验收。** 用 0、1、3、4、8 张同尺寸贴图，交替键盘、鼠标选择，临时关闭其中一张再确认。检查旧编号不误恢复新窗口、Esc 清除描边、Ctrl+Shift+F10 仍可用、负坐标副屏与 150% 缩放下菜单跟随点击。若新增一层让常见操作更慢，先只保留提示与焦点修正。

<a id="d03"></a>

### D03 在本地搜索里跨查询收集文件，一次拖出

**M · 首选新增 · 先做 D01。** 例如先搜「合同」，在结果行选择「暂存」，再搜「现场图」加两张照片，最后搜「报价表」。底部从「已选 1」更新为「已选 4」，按加入顺序展开，拖动数字把手，或从键盘选择「复制 4 个文件」。只移除篮内引用，原文件保留。普通 Enter 仍只打开当前行，点击行内复制仍只复制该文件。

**落点与边界。** [结果行](../../apps/ui/src/local_search/rows.rs#L392-L409)和[原生拖放](../../apps/ui/src/file_drag.rs#L168-L198)目前一次传一个路径。[搜索刷新](../../apps/ui/src/local_search/query.rs#L228-L246)按路径恢复活动项，暂存顺序应独立于行号和查询版本。第一版只接受用户主动加入、能核对的本地普通文件。按完整路径去重，显示同名文件所在目录。禁止后台递归、摇鼠标召唤、搬动原文件和自动生成临时副本。沿用[文件列表上限](../../apps/ui/src/clipboard/formats.rs#L369-L371)，最多 128 项、编码块 256 KiB。达到任一上限就提示，不能默默截断。

**防错。** 参考 FileShelf 的 [`DragShelfItems`](https://github.com/lartpang/FileShelf/blob/333974a96f348b1dc807d7bc915bb7e07bb6960e/src/FileShelf.Win/MainWindow.xaml.cs#L1103-L1178)，交付前核对是否丢失、换名或换版。大小和修改时间只用于发现变化，无法单独保证文件没被替换。发现异常先停，给出「移除失效项」或「重新选取」，不把同名结果自动补入。只向目标提供 [`CF_HDROP`](https://learn.microsoft.com/en-us/windows/win32/shell/clipboard#cf_hdrop) 和复制效果。提取结果时区分 [`DoDragDrop` 取消、落下与实际效果](https://learn.microsoft.com/en-us/windows/win32/api/ole2/nf-ole2-dodragdrop)。现有 `result.ok()` 没提供这层区分，新功能不可凭它自动清空。

**寿命与验收。** 先用[面板隐藏 60 秒后回收](../../apps/ui/src/local_search.rs#L370-L406)的现有生命周期，明确显示「临时选择，隐藏 60 秒后清空」。退出和超时即丢弃，拖出取消或目标拒绝时保留到本次会话结束。显式复制后，Windows 剪贴板里的路径仍可被其他程序读取。用 4 次查询选 6 项，含同名、重复选、排序、F5、改名、拖出中按 Esc、拖动中失焦。验收目标是只需一次向目标交付、顺序和数量一致、原文件零变更。若试用经常因切窗超过 60 秒而重选，另评估用户主动延长一次。

<a id="d04"></a>

### D04 一张贴图直接移到另一块屏，移错了能撤回

**M · 多屏用户优先。** 调试时主屏放编辑器，外接屏看参考图。贴图挡住编辑器后，右键「移到屏幕 → 屏幕 2 · 2560 × 1440」，贴图在目标工作区保持相近的相对位置和当前倍率。手移、缩放、重新编组或显示器布局变化前，可点「移回原位」撤回这一次操作。

**现状与边界。** [截图前的选屏](../../apps/host/src/surface/monitor_choice.rs#L26-L85)有编号和几何布局，[贴图位置约束](../../apps/host/src/surface/placement.rs#L134-L197)能响应显示器变化。新增的是用户对一张现有贴图主动指定目标。复用[普通贴图可移动条件](../../apps/host/src/surface/pin/motion.rs#L14-L63)，第一版仅处理普通、可交互、未编组且不在编辑的静态贴图。屏幕只显示相对位置、编号和分辨率，不截取桌面缩略图。穿透中的贴图必须先手动恢复，避免意外改变穿透状态。保留[编组联动](../../apps/host/src/surface/pin/group.rs#L161-L214)的既有语义。多张图同屏整理另见 [V04](visual.md#v04)，两个动作可共用窗口身份校验。

**验收。** 用横竖屏、同分辨率双屏、负坐标和不同缩放。目标过小时顶边能拖到，倍率、原图与重截坐标保持不变。展开菜单后拔屏或贴图已被替换，取消本次换屏。只记本次位移信息，关闭即丢弃，单屏不显示换屏入口。

<a id="d05"></a>

### D05 演示前只暂停自动划词 15 分钟

**M · 需要短时间安静、仍须截图及收提醒的场合。** 现有[进程级暂停和手动名单](../../apps/host/src/tools/pause.rs#L171-L249)适合某个应用。演示时可能来回切换浏览器、文档和终端，逐进程暂停要重复操作。[游戏模式](../../apps/host/src/tools.rs#L281-L300)还会暂停功能键，[提醒投递](../../apps/host/src/todo/runtime/reminders.rs#L56-L62)也会检查它。

**路径。** 在托盘现有自动划词菜单内选「全部暂停 15 分钟」，显示「暂停至 15:40 · 立即恢复」。计时只作用于本次运行的自动划词。手动划词、截图、复制历史和提醒不因它变化。强调这项控制不会阻止手动发送或剪贴板记录。若有保密要求，继续使用长期手动名单、关闭相应功能等入口。

**落点。** [手势受理](../../apps/host/src/tools/gesture.rs#L225-L295)与[自动请求复核](../../apps/host/src/tools.rs#L144-L170)都要检查本次暂停。暂停时撤销尚未完成的自动手势，屏蔽已失效的返回结果。借鉴 [Stretchly 的时长菜单](https://github.com/hovancik/stretchly/blob/7b93fcdc3cb31ad947cfc61de3a3dda28f77a081/app/utils/pauseMenu.js#L1-L14)，用一个到期时间和一次唤醒，避免逐秒刷新、监测麦克风或摄像头。到时只撤除临时限制，全局关闭、游戏模式、当前进程暂停和持久名单仍分别生效。

**验收。** 用模拟时间测试到期前后、续期两次、睡眠跨过时限、快到期时手动关闭、旧请求迟到。确认到期只影响下一次新划词，用户的关闭选择优先，手动键仍受原有密码框等限制。

<a id="d06"></a>

### D06 预览 JSON 保留原始值，查找只覆盖展示范围

**S 修复提示与默认原文，M 增补可靠排版和查找。** 搜索面板已经支持 Space 预览。[读取路径](../../apps/host/src/local_search.rs#L1368-L1465)至多先取 512 KiB 文本，JSON 经 `serde_json::Value` 解析后再输出，[界面](../../apps/ui/src/local_search/preview/view.rs#L511-L525)在 JSON 格式化失败时一律提示「不是有效的 JSON」。合法文件截在半个字符串处也会进该分支。重复键、长整数经过解析再生成还可能丢失信息。见[合成复核](evidence.md#json)。这影响预览可信度，原文件未被修改。

**先保真。** 例如 `{"id":"A","id":"B"}` 当前排版后只剩第二项。默认展示解码后的「原文」，再提供「排版」切换。格式化时保留键顺序、重复键、数字原字面量和字符串转义，只改变字符串外的空白。不能确认保真就退回原文。区分「仅预览前 512 KiB，未核验完整文件」「完整读取，无法按 JSON 排版」「排版结果过长」。原文若做换行规范化或损失性解码，不能声称字节级一致。截在 UTF-8 多字节字符或 UTF-16 代理对中间时，退至可完整显示的边界。参照[图片读取](../../apps/host/src/local_search.rs#L1404-L1418)多读一个哨兵字节判断是否确有后文，区分输入字节上限与排版后的字符上限。

**在预览里找内容。** 在可读文本预览内按 Ctrl+F，输入临时关键词，回车和 Shift+Enter 前后跳转，Esc 依次关闭查找、预览、面板。查找框输入空格或使用中文输入法时，不能触发[原来的预览键或打开动作](../../apps/ui/src/local_search.rs#L411-L467)。[QuickLook 的空格冲突反馈](https://github.com/QL-Win/QuickLook/issues/1110)可作回归样本。搜索只扫本次已展示文本。代码另有 [4,000 行限制](../../apps/ui/src/local_search/preview/view.rs#L315-L373)，Markdown 还有 2,000 个块及单代码块 400 行限制，首版可先支持纯文本、代码与 JSON 原文。截断后显示「当前预览内未找到」，禁止推断整份文件无匹配。切换文件时清除旧命中，复用[单个后台预览任务](../../apps/ui/src/local_search/preview.rs#L41-L74)，不建全盘索引。

**验收。** 用小型完整、恰好 512 KiB、超出 1 字节的合法 JSON、同名键、超长整数、指数记法和转义序列，比较两种视图的非空白记号。另放一组命中在第 4,000 与 4,001 行，确认计数、选中和限制提示一致。切换文件、失焦重开后不得沿用前一文件的结果。

<a id="d07"></a>

### D07 框选完成后，Tab 把焦点交给截图工具栏

**M · 适合习惯用键盘或不便精确点击的用户。** 现有[快捷键](../../apps/host/src/surface.rs#L1629-L1680)覆盖常用画笔、矩形、箭头等操作。若常用动作藏在「更多」里，用户还得寻找小按钮。框选前保留 Tab 选屏，普通截图完成选区且未输入文字时，Tab 才进入工具栏。焦点框、工具名和已有快捷键一起出现，方向键浏览，Enter 调用当前动作，Esc 先退回选区。只在进入导航后显示辅助标签，不永久增加工具栏高度。

**落点。** 直接使用[已排版的按钮与菜单](../../apps/host/src/surface/editor/toolbar.rs#L448-L470)和[模式下实际可用的动作](../../apps/host/src/surface/editor/toolbar/mode.rs#L35-L103)，按显示顺序移动，禁用项给出原因，窄屏仍可进「更多」。复杂模式可随后扩展。禁止通过屏幕坐标模拟点击。复用已有确认，切换模式不自动复制、保存或发图。文字编辑、选字、调色板、取色、录制确认、已有菜单优先处理按键。该提案仅覆盖键盘操作，读屏支持需要单独检查焦点、名称和可访问性接口。

**验收。** 不用鼠标完成「框选后打开更多 → 选择动作 → 取消 → 回到原选区」。覆盖 Tab 切屏、精简模式、完整模式、150% 缩放、文字输入、按住 Enter 和连续两次 Esc。导航时方向键不能同时移动选区，焦点框不进入复制或导出图。若纯方向导航已足够快，暂缓字母编码和环形菜单。

<a id="d08"></a>

### D08 快捷键页只看有问题的项，点一次列出同键命令

**S · 帮用户查出快捷键为什么没反应。** [Ctrl+K](../../apps/ui/src/home/search.rs#L444-L472)已经能按快捷键文字定位。[`shortcut_hint`](../../apps/ui/src/home/recorder.rs#L250-L289)还能解释暂停、无效和内部重复。缺口是用户需要逐个悬停找原因。建议在快捷键页增加「需处理 2」筛选，点一条显示「同一按键也用于……」，并可分别定位相关命令。菜单用浮层，关闭后不挤动原列表。

**判断边界。** 沿用[注册结果和保存状态](../../apps/host/src/tools/keys.rs#L61-L100)。未设置不算故障，游戏暂停显示一次总提示，不能把所有键都算作冲突。重复键列出本应用命令。仅知注册失败时写「系统未能注册，可能已被占用」，避免猜测外部应用名称。仅本次生效的设置独立列为保存问题。筛选和查看不调用 `RegisterHotKey`，不触发[改键时临时注销热键](../../apps/host/src/tools/keys.rs#L261-L275)。

**验收。** 构造未设、已注册、同键重复、系统拒绝、保存失败、主进程未回应六种状态，切换游戏模式再恢复。计数按命令去重，查看动作不修改键值。原 Ctrl+K、Shift+Enter、右键清除和 Ctrl+Shift+F10 保留。

<a id="d09"></a>

### D09 选字还没结束时，明确提示下一步

**S · 候选试验。** [GPUI 输入框](../../apps/ui/src/input.rs#L645-L691)已经画组合文本并定位候选。待办[提交前检查](../../apps/ui/src/todo/editor.rs#L705-L718)和本地搜索[组合期间的按键避让](../../apps/ui/src/local_search.rs#L411-L419)也已存在。若用户以为回车会直接保存或打开文件，可在「快记待办」或「本地搜索」当前提交提示的位置，暂时显示「输入法选字中」，结束后恢复原提示。仅借 ImTip 把状态放在输入动作旁的思路。

**边界与验收。** 只读应用自身的 `composing()`，不扫描其他窗口、不读取键盘布局、不替用户切换中英文。组合输入不等于当前系统输入法语言。用中文拼音、日文转换、纯英文、取消候选和焦点切换，确认提示不抢焦点、不挡候选、不读出预编辑正文。若提示闪烁、打断读屏或不比原来的组合下划线更清楚，就保留现状。

## 暂缓什么

- **系统级窗口管理和键鼠手势。** 仅为移动一张贴图，没有理由记录所有窗口或为摇鼠标另装全局监听。
- **长期文件架、混合内容仓库。** 文件暂存只包含主动选择的路径。文本、截图与片段已有其他入口，多一种长期历史会扩大清理和备份范围。
- **全盘内容索引与持续输入法提示。** 用户主动预览后才读取一份文件，输入反馈只在自家输入框内生效。两种做法都能直接用现有组件验证收益。
