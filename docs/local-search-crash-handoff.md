# DeepSeek 修复交接 · 本地搜索显示「正在搜索」后退出

**2026-12-18 · 0.9.3 Windows x64 · 已定位，源码已修复（`d1efd20`）并随 22:36 的 Setup 入包，未签名，实机待确认。** 用户实测输入搜索词后，页面显示「搜索中」，稍后自动退出。三份已有崩溃转储均指向同一处 GPUI panic。**只要有可显示的结果，面板就会在构建第一行时重复读取正在渲染的 `Search` 实体，导致搜索子进程崩溃。** 修复位置是 [`render_row`](../apps/ui/src/local_search.rs#L1191-L1194) 和[它的调用处](../apps/ui/src/local_search.rs#L2013-L2019)。

## 可直接发给 DeepSeek

> 请修复 Highlighter-Native 独立本地搜索面板有结果时闪退的问题。先读 `AGENTS.md`、`docs/handoff.md` 开头和 `docs/local-search-crash-handoff.md`。保留已有改动。让同步的 `render_row` 直接借用当前 `&Search`，弱引用仅供后续事件回调使用。保留分页、图标、高亮、选择、拖放和预览。按本次授权范围工作，不启动应用、不打包、不推送。完成后小粒度本地提交，回填改动、检查范围和实机待确认项。

## 修复记录（2026-12-18，源码修复并已随 22:36 Setup 入包）

按用户本轮授权在 `d1efd20` 修复 [local_search.rs](../apps/ui/src/local_search.rs)：`render_row(search: &Search, weak: &gpui::WeakEntity<Search>, index: usize)` 直接读取传入的当前 `Search`，不再在同步构行时 `weak.upgrade()` / `view.read(cx)`；`Search::render` 在 `ensure_icons(loaded, cx)` 后以 `render_row(self, &weak, index)` 构建可见行（[定义](../apps/ui/src/local_search.rs#L1191-L1194)、[调用处](../apps/ui/src/local_search.rs#L2013-L2019)）。`weak` 仅保留给单击/双击、按下、移动拖出、松开与「打开所在目录」「复制文件」「复制路径」的后续事件回调；每页 30 条分页与滚动追加、Shell 图标缓存与异步回填、高亮、选择、拖放、预览、空态/错误/等待分支均保持原样，未改其他文件。

**检查范围**　修复轮只做源码静态核对与 `git diff` 检查：`render_row` 仅此一处调用，同步构建路径中不再有 `weak.upgrade()` 或 `view.read(cx)`，回调闭包不捕获借入的 `search`/`item`，只捕获各自的 `WeakEntity` 克隆与复制出的显示数据；修复轮按当时授权未编译、未运行任何测试/CI/自动化、未启动应用、未安装、未打包或推送。后续打包轮已按用户「构建setup安装包」要求完成离线编译与制包，见下段；22:15 的 0.9.3 Setup 不含此提交，22:36 的新包已包含。

**打包与构建检查**　在 `d1efd20`（文档 `8966948`）上以锁定依赖离线 Release 构建主窗、宿主、划词工具栏、电量读取器与独立 OCR；`pwsh -NoProfile -File tools/setup/build.ps1 -VerifyPayload` 成功，7-Zip 解包核对 16 项载荷哈希，第三方声明 294 个 crate、213 份去重文本。新包 **34,605,885 字节**，SHA-256 `982679025bb70d6be29110d60d04c737cb021d702b934fb6806de2d7a88a7e59`，未签名，ProductVersion 0.9.3 / FileVersion 0.9.3.0；成品摘要与校验文件一致。构建与制包期间未运行测试/CI、未安装、未启动应用、未推送；制包前已将 22:15 的 `1c3310a` 包原样移存 `dist/history/0.9.3-1c3310a/`。

**实机待确认**　待用户自行安装含 `d1efd20` 的 22:36 Setup 后，按下方「修复完成的判断标准」逐项确认；当前状态为已离线编译并入包，仍未实机确认。

## 实机证据与版本

按进程 ID 匹配 Windows 应用程序错误事件与转储，三份转储中的启动命令均包含 `highlighter-native.exe` 和 `--local-search-ui`。这是[宿主单独启动的搜索子进程](../apps/host/src/local_search.rs#L1564-L1595)，对应[独立面板入口](../apps/ui/src/main.rs#L731-L733)。排查范围是「工具 → 本地搜索」或默认 Alt+F 打开的面板。主窗 Ctrl+K 的设置定位、剪贴板搜索和截图历史搜索走其他代码。

| 12 月 18 日崩溃时间（本地） | 对应的 0.9.3 包及源码 | UI 映像时间戳 | 结果行内的调用返回地址（RVA） |
|---|---|---|---|
| 20:15:10、20:43:54 | 19:55 · `3c6f707` | `0x6b251efa` | `0x838a0a` |
| 22:16:57 | 22:15 · `1c3310a` | `0x6b253fb4` | `0x3572aa` |

从[两个已交付包](handoff.md#最近交付和安装说明)只读提取 UI 映像到内存，按转储的模块时间戳与映像大小配对。当前安装的 UI、22:15 包内 UI 和本地 Release 的 SHA-256 一致，均为 `82513f6d144f734032a138cf2face1455f3f5dec5a967c8387abbd191e11f94d`。这是 UI 可执行文件的摘要。导航改版前已有同样故障，回到 19:55 包仍受影响。

三次事件均报 `ucrtbase.dll`、`0xc0000409`、参数 `7`。定位依据来自异常线程栈。将栈上的格式串、两个参数和源码位置指针映射到对应映像，三次都能还原出以下报错，位置均为 GPUI 0.3.0 的 `src/app/entity_map.rs:184:32`。上表返回地址所在函数同时引用 `local-search-row` 和 `local_search.rs` 的行渲染代码。

```text
cannot read highlighter_native::local_search::Search while it is already being updated
```

原始转储、搜索词和用户文件路径不入库。以上来自已有故障记录，本轮未主动复现。

## 为什么看起来像搜索超时

以下行号按 `1c3310a` 标注，交接时的 `25a9b52` 仅追加文档。

1. [输入监听](../apps/ui/src/local_search.rs#L497-L506)跳过输入法组合态。[查询开始](../apps/ui/src/local_search.rs#L638-L679)时清空列表，设 `searching = true`，普通输入防抖 60 毫秒。22:15 版的[等待提示](../apps/ui/src/motion.rs#L230-L246)在等待约 150 毫秒后才显示。返回快时也可能直接闪退。
2. [查询回填](../apps/ui/src/local_search.rs#L691-L717)校验序号，结束等待，写入结果与可见条数并通知重绘。初次最多展示 [30 条](../apps/host/src/settings/search.rs#L8)。全部失败或零命中时 `loaded == 0`，没有结果行，只走[错误或空态](../apps/ui/src/local_search.rs#L2040-L2051)。只验证空态会漏掉故障。
3. [`Search::render`](../apps/ui/src/local_search.rs#L2013-L2023) 正持有 `&mut self`。`cx.entity().downgrade()` 指向这个 `Search`。`.map(...).collect()` 在当前调用内立即构建各行。第一行的 [`weak.upgrade()` 和 `view.read(cx)`](../apps/ui/src/local_search.rs#L1191-L1197) 又向 GPUI 读取自己，在取出具体条目、计算高亮或处理点击之前就触发 panic。
4. [锁定的 GPUI 0.3.0](../Cargo.lock#L1512-L1515) 在 `src/view.rs:193` 通过 `view.update` 调用渲染。`src/app.rs:3611–3615` 在回调前取出实体，结束后放回。`src/app/entity_map.rs:180–184、295–312` 显示此时读取会进入 `double_lease_panic`。弱引用能升级只说明实体还存活，不能保证渲染期间可再次读取。

这解释了为何等待之后窗口消失。查询超时在[查询层](../apps/host/src/local_search.rs#L958-L973)按错误处理。[失焦或 Esc 隐藏面板、60 秒后回收](../apps/ui/src/local_search.rs#L917-L967)是另一条路径，无法解释上述三次 panic。

## 建议的最小修改

只改 `apps/ui/src/local_search.rs`。让 `render_row` 接收 `&Search`，保留行内的 `search.*` 访问。移除 `cx` 参数和函数开头通过弱引用重新读取视图的代码。下面是当时的建议差异，已由修复提交 `d1efd20` 应用。

```diff
-fn render_row(weak: &gpui::WeakEntity<Search>, index: usize, cx: &mut App) -> AnyElement {
-    let Some(view) = weak.upgrade() else {
-        return div().into_any_element();
-    };
-    let search = view.read(cx);
+fn render_row(search: &Search, weak: &gpui::WeakEntity<Search>, index: usize) -> AnyElement {
     let Some(item) = search.results.get(index) else {
         return div().into_any_element();
     };
@@
         let rows = (0..loaded)
-            .map(|index| render_row(&weak, index, cx))
+            .map(|index| render_row(self, &weak, index))
             .collect::<Vec<_>>();
```

- 先保留 `self.ensure_icons(loaded, cx)`，再只读借用 `self` 生成各行。无需复制整个结果集，也无需引入每行任务。
- 保留[行内交互](../apps/ui/src/local_search.rs#L1274-L1458)里各自克隆的弱引用。回调发生时再 `update`。避免让闭包捕获借来的 `search` 或 `item`。输入框的 `self.input.read(cx)` 读取的是另一个实体，保持原样。
- 不改 Everything 协议、超时、等待动效或窗口回收策略。不捕获并吞掉 panic，不以跳过非空行规避问题。

## 修复完成的判断标准

**源码核对**　同步构建结果行时只使用借入的当前状态，所有读取和事件绑定均无需重新获取正在渲染的 `Search`。零条与非零条的显示分支都保留。查询层单测或编译结果无法证明面板渲染已恢复。

**待用户安装修复版后确认**　下表是验收标准，定位轮与修复轮均未执行实机验证。

| 场景 | 应看到的行为 |
|---|---|
| 先搜有一条已知命中的词，再换另一个有结果的词 | 首行和新结果都能显示，等待提示消失，窗口保持可输入。图标返回后的重绘也不退出。 |
| 命中超过 30 条 | 首批正常，滚动或向下选中可到第 31 条。切换排序、分类或匹配路径后仍能显示结果。 |
| 快速改词、清空、无命中或查询失败 | 只显示最新查询。清空回到输入提示，零命中显示「没有找到结果」，失败显示错误，仍可再次输入。 |
| 选中结果后操作 | 单击、上下键、空格预览、Esc 先关预览再隐藏仍可用。打开、定位、复制和文件拖出仍作用于对应行。 |

按 [AGENTS.md](../AGENTS.md) 和当前用户授权执行。旧交接中的有限测试例外不自动沿用。定位轮仅查阅源码和已有记录、写交接，未改产品代码、编译、测试、启动、安装、打包或推送；修复轮的范围与提交见上方「修复记录」。修复后在[总交接](handoff.md)中分别记录源码提交、是否入包及实机确认状态。
