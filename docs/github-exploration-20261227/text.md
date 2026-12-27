# 从一段原文到一件事，怎样减少核对、重抄和误填

2026-12-27 · Windows 11 x64 · Highlighter Native 源码 `6a56739` · 22 个 GitHub 项目 · 8 项建议 · [总览](README.md)

收到停服通知，怎样确认待办的截止时间？翻译设备说明，怎样发现少了一个零？公告改了两次，怎样找出改动的那句话？建议把这三项核对操作分别放进待办草稿、双语对照和剪贴板多选里。若先做一项小改动，选 T06，直接展示现有重复规则算出的下一次时间。

**判断依据。** [用户反馈](../progress.md#todo-transfer-feedback-20261227)涉及 0.9.4.7 转入停服通知时得到空清单。0.9.4.8 已接入收件人视角和限定的本机建议，实机效果待确认。T01 解决的是有了结果之后怎样核对它。其余场景来自工具对照和源码分析，使用频率仍是假设。

**去重。** [12 月 24 日](../experience-20261224/README.md)、[25 日记录](../progress.md#experience-setup-20261225)、[26 日](../experience-20261226/README.md)和[待办复验](../todo/validation.md)已有合并复制、按来源筛选、查历史、OCR 选段校对、按应用手动划词、多次提醒、模板、依赖、手动与 AI 转入、文件来源行、完成明细。原清单底部的已完成分组在本次源码中可见，未入 [0.9.4.8](../progress.md#todo-transfer-setup-20261227)。以下建议均未开发、未实测。

## GitHub 样本

下表把上游能力、取舍和证据分开。源码和文档尽可能指向读取时的提交，讨论仅用于理解需求和反例。只参考行为，不建议直接引入这些项目、运行时或规则库。

| 项目 | 可核对的行为 | 对本应用的取舍 | 直接证据 |
|---|---|---|---|
| [wanasit/chrono](https://github.com/wanasit/chrono) | T01 · 解析时保留原句位置、参考日期、起止和明确给出的分量。 | 把「明天」和算出的日期并排给人核对。中文仅部分支持，借接口设计。 | [结果字段](https://github.com/wanasit/chrono/blob/610605f07e49ebfab5e1d346cd5b6a1a08e567b2/README.md#L147-L159)、[已知与推定](https://github.com/wanasit/chrono/blob/610605f07e49ebfab5e1d346cd5b6a1a08e567b2/src/results.ts#L148-L178)、[语言范围](https://github.com/wanasit/chrono/blob/610605f07e49ebfab5e1d346cd5b6a1a08e567b2/README.md#L39-L40) |
| [shinyke/Time-NLP](https://github.com/shinyke/Time-NLP) | T01 · 可指定时间基准，预处理先去空白、转数字，再合并相邻时间词。 | 参考中文表达，但保留原文位置映射。清洗串的下标不能直接高亮原文。 | [基准时间](https://github.com/shinyke/Time-NLP/blob/e8dabd5dfe12584ba305a82f0e57871eb7d0b34e/src/com/time/nlp/TimeNormalizer.java#L96-L110)、[预处理与相邻匹配](https://github.com/shinyke/Time-NLP/blob/e8dabd5dfe12584ba305a82f0e57871eb7d0b34e/src/com/time/nlp/TimeNormalizer.java#L183-L228) |
| [translate/translate](https://github.com/translate/translate) | T02 · 数字一致性检查列出拼写、顺序变化等误报来源。 | 比较同段内数字及出现次数，单纯重排不弹警告。 | [numbers](https://github.com/translate/translate/blob/e151d05b7f26c683a485504ed90986bc751cf7c8/translate/filters/checks/standard.py#L771-L785) |
| [ArisRhiannon/locqa](https://github.com/ArisRhiannon/locqa) | T02 · 游戏与视觉小说本地化检查把变量漏写、增写、重复分开。 | 先认少量明确的占位符。方括号在普通文章里也可能是引用，首版不套用游戏规则。 | [检查项](https://github.com/ArisRhiannon/locqa/blob/2e3acf8d2d504f576cc048be09e5ef93c89c05df/README.md#L20-L33) |
| [WeblateOrg/weblate](https://github.com/WeblateOrg/weblate) | T02 · 校验可以忽略，编辑后更新，匹配超时与通过分开处理。 | 给「跳至下一条」「本次忽略」。检查中断显示未检查。 | [检查行为](https://github.com/WeblateOrg/weblate/blob/9cc33a3ce00a71d30719d6d2d5ad936a0a2b31b3/docs/user/checks.rst#L4-L23) |
| [ryu1kn/vscode-partial-diff](https://github.com/ryu1kn/vscode-partial-diff) | T03 · 编辑器里能先标记片段，再拿另一段或剪贴板来比较。 | 首版用现有多选明确两条。无选区时不扩大到整篇。 | [选段命令](https://github.com/ryu1kn/vscode-partial-diff/blob/59dadff75dec4fad86e592871c19649347dbd32f/README.md#L24-L47) |
| [pnedev/comparePlus](https://github.com/pnedev/comparePlus) | T03 · Notepad++ 可只对比选区、看字符差异和特有行，支持忽略空白。 | 先做逐处定位，保留精确模式。忽略空白容易掩盖重要差异。 | [功能与选项](https://github.com/pnedev/comparePlus/blob/65cebf07d7fba48f5be7303542af8e5047ebd25d/README.md#L6-L14) |
| [edmonl/unicode-highlight.nvim](https://github.com/edmonl/unicode-highlight.nvim) | T03 · 编辑器以虚拟文字标注零宽空格、不换行空格等字符。 | 标签只参与显示，绝不写进复制结果。 | [显示方式](https://github.com/edmonl/unicode-highlight.nvim/blob/69551bbabaf93a6a234f29051c088d6de7c1817d/README.md#L7-L17) |
| [Pumpkin02/clean-paste-for-translate](https://github.com/Pumpkin02/clean-paste-for-translate) | T04 · PDF 复制时结合空行、缩进、列表、估算行宽和连字符处理折行。 | 让用户决定可疑断点。多栏和代码不能凭行宽强行合并。 | [连字符](https://github.com/Pumpkin02/clean-paste-for-translate/blob/415ec78517dcf0e36490fbc4f159221e0610d460/extension/src/clean.js#L89-L132)、[段落边界](https://github.com/Pumpkin02/clean-paste-for-translate/blob/415ec78517dcf0e36490fbc4f159221e0610d460/extension/src/clean.js#L145-L201) |
| [huacnlee/autocorrect](https://github.com/huacnlee/autocorrect) | T04 · Rust 文案工具支持混排检查及差异建议。 | 先给可见修改清单，保留用户原来的中英文间距。 | [检查与改写](https://github.com/huacnlee/autocorrect/blob/e1a75da3faa9b1f005db97b77f47eb67abe1395e/README.md#L19-L39) |
| [Ryan-the-hito/Avocado](https://github.com/Ryan-the-hito/Avocado) | T04 · 对中英数混排、脚注符号和引号有不同清理规则。 | 将引用号、角分、角秒、金额当作反例，避免「一次清理全部」。 | [符号规则](https://github.com/Ryan-the-hito/Avocado/blob/8f7a0ccc6bff60c4d3c3d92b5d96d5de4e8ff877/README.md#L9-L22)、[混排处理](https://github.com/Ryan-the-hito/Avocado/blob/8f7a0ccc6bff60c4d3c3d92b5d96d5de4e8ff877/README.md#L39-L74) |
| [gityeop/FlowClip](https://github.com/gityeop/FlowClip) | T05 · macOS 工具把历史、按顺序粘贴、合并剩余文本分开。 | 复用勾选顺序，另设一次性进度，避免最近复制的条目挤进来。 | [两栏表单示例](https://github.com/gityeop/FlowClip/blob/b8a642011bab6ed8f59ce143ca4008f8d09fb7be/README.md#L15-L33) |
| [Opingur/PasteQueue](https://github.com/Opingur/PasteQueue) | T05 · Windows 队列支持回退和重置，整块保留多行文字，也说明快捷键冲突。 | 保留上一项。沿用现有面板呼出键，避免占用另存为。 | [行为及冲突](https://github.com/Opingur/PasteQueue/blob/9fa19f45fad3b1a77c35f08d1868b5db57d6d6b7/README.md#L7-L28) |
| [hluk/CopyQ](https://github.com/hluk/CopyQ) | T05 · 官方文档给出两条自定义命令，把新内容排队并按加入顺序粘贴。维护者另问如何用一个快捷键选定集合。 | 借顺序与失败时停下的设计。只让用户主动勾选，逐项复制，不自动收集或代按粘贴。 | [队列示例](https://github.com/hluk/CopyQ/blob/d2f24b4082aa52955a8ee9cbe9b3ca0ef04d59ae/docs/command-examples.rst#L48-L86)、[维护者回复](https://github.com/hluk/CopyQ/issues/3348#issuecomment-3794833494) |
| [obsidian-tasks-group/obsidian-tasks](https://github.com/obsidian-tasks-group/obsidian-tasks) | T06 · 清楚区分按原日期和按完成日重复，单列月底行为。 | 沿用本应用的跳过漏期和月底规则，展示算出的结果。 | [两种基准与月底](https://github.com/obsidian-tasks-group/obsidian-tasks/blob/8bba9ce12c58186abef72d54b79d97b4f5c8e4ee/docs/Getting%20Started/Recurring%20Tasks.md#L76-L125) |
| [will-be-done/will-be-done](https://github.com/will-be-done/will-be-done) | T06 · 日历可预览未来的重复项，并从预览回到模板。 | 先放重复设置框。预演和已创建的后续任务要有不同标记。 | [预览与定位用例](https://github.com/will-be-done/will-be-done/blob/5cde8d11c6b8b4684c4733671449f7ba6b715f08/apps/web/e2e/recurring-task.spec.ts#L62-L96)、[v0.13.0 发布说明](https://github.com/will-be-done/will-be-done/releases/tag/v0.13.0) |
| [espanso/espanso](https://github.com/espanso/espanso) | T07 · 文本扩展器用表单收集字段，有文本、选择及列表控件。 | 只借显式表单，首版用单行文本，无需全局监听输入。 | [控件实现](https://github.com/espanso/espanso/blob/2338a25e4173b12320bc791bc65969ffbb3390e5/espanso-modulo/src/sys/form/form.cpp#L46-L74)、[表单文档](https://espanso.org/docs/matches/forms/) |
| [chhoumann/quickadd](https://github.com/chhoumann/quickadd) | T07 · 笔记插件把快速捕获、模板化创建拆成不同动作。 | 快记保持直接保存。只有用户选中模板后才询问复用字段。 | [快速捕获与模板](https://github.com/chhoumann/quickadd/blob/239de9315b2cd0c9c053a2841a3a561a2858dec4/README.md#L11-L24) |
| [danielo515/obsidian-modal-form](https://github.com/danielo515/obsidian-modal-form) | T07 · 表单值按字段名填入模板，另有命令与变换。 | 只做显式字段绑定，同名值只填一次，无命令、嵌套、脚本。 | [变量语义](https://github.com/danielo515/obsidian-modal-form/blob/ee544832dc5964f9ca59b42ef83a74f516c8d51d/docs/templates.md#L3-L28) |
| [ClearURLs/Rules](https://github.com/ClearURLs/Rules) | T08 · 规则库给通用参数配套维护大量站点例外。 | 先只建议少量明确参数。登录和下载链接保留原样。 | [规则与例外](https://github.com/ClearURLs/Rules/blob/0024e1640fb7fe28be7309963685946e37e575dc/data.min.json#L251-L300)、[参数例外](https://github.com/ClearURLs/Rules/blob/0024e1640fb7fe28be7309963685946e37e575dc/data.min.json#L315-L332) |
| [sindresorhus/normalize-url](https://github.com/sindresorhus/normalize-url) | T08 · 参数删除、排序、重写及编码会一起改变结果。 | 对分享副本只删用户勾选的原串区间，避免重写无关部分。 | [过滤和重写](https://github.com/sindresorhus/normalize-url/blob/5d0151dd3a702f96becc90241331259d5642b735/index.js#L637-L672)、[编码副作用](https://github.com/sindresorhus/normalize-url/blob/5d0151dd3a702f96becc90241331259d5642b735/readme.md#L42-L46) |
| [kisst/link-clear](https://github.com/kisst/link-clear) | T08 · 从仅依赖上游规则走向维护自己的规则分支、更新和扩展。 | 把持续维护成本算进决策，暂不接第三方动态规则。 | [取舍记录 ADR 0008](https://github.com/kisst/link-clear/blob/814aeb65bc44a5cd56685bdbd4ca679c5602d620/docs/adr/0008-own-rules-fork-with-extensions.md#L5-L54) |

## 八个可独立取舍的改动

成本按变更范围估计。S 可复用本模块的现有计算与控件，M 需要新的交互或跨模块校验，L 涉及跨窗口生命周期与系统副作用。文中的容量和时限若标为建议值，应在样机上再定。

<a id="t01"></a>

### T01 待办草稿里的时间可以回看原句

**建议优先 · M · 参考 Chrono、Time-NLP。** 收到「今晚停服，明日恢复」一类通知时，比多建两条任务更有价值的是知道哪个时间对应准备、哪个只能用来检查。

- **现状。** [分析请求](../../apps/ui/src/todo/import/analysis.rs#L129-L187)已有勾选范围、版本和取消校验。[模型返回结构](../../apps/host/src/ai/todo.rs#L74-L155)没有每项的原文位置。现有[文件行号](../../apps/ui/src/todo/import/review.rs#L7-L17)保存的是文件诊断，不能拿来冒充每条模型草稿的来源。[本机停服规则](../../apps/host/src/todo/recognize/notice.rs#L23-L63)能确定单个明确时段，并拒绝模糊跨日和多时段。
- **交互。** 在[草稿的可做时间或截止](../../apps/ui/src/todo/import/view/tasks.rs#L430-L454)下方放一行「核对时间」。点开显示「本机推算 · 按 12 月 27 日 16:00 理解『今日』」「同一时间出现在选文第 3 行」「多处匹配」或「仅模型建议」。点行号临时高亮原句，返回时保留勾选、关系、草稿和滚动位置。允许清空或手改，手改后撤掉旧依据。只给出日期时，区分原文与规则补出的时分。
- **边界。** 首版不要求模型返回坐标。在本机以请求发起时刻、[已勾选行](../../apps/ui/src/todo/import/draft.rs#L170-L198)和草稿编号为准，匹配明确日期、时刻及既有相对词。一次提取时间候选，保存从送出片段到编辑器的 UTF-8 范围映射，避免对最多 500 条草稿反复扫全文。[日期式截止与明确的 23:59](../../apps/host/src/todo/clock.rs#L63-L82)会落到同一分钟，需要在解析成分钟之前记住原文精度，不能事后猜。按[当前时钟约定](../../apps/host/src/todo/clock.rs#L1-L16)使用本地日历。同一时刻只说明数值一致，无法证明模型理解了责任、截止或承诺。不同草稿共享同一时刻时不擅自指认。原句、位置、计算依据只随本次预览生存，原有「关联来源」授权独立。
- **版本核对。** [分析返回](../../apps/host/src/ai/todo.rs#L138-L166)现只有任务列表和来源种类。应把宿主实际使用的基准分钟随本批返回，不能在界面收到回复时重算。[删除后新增可复用空编号](../../apps/ui/src/todo/import/review.rs#L292-L313)，删除同步清除对应依据，手动新增项不得继承旧编号的原句。
- **验收。** 固定本地时间 2032-02-28 16:00，勾选「今日 17:00 至明日 12:00 停服」。若触发本机建议，准备项截止 2 月 28 日 17:00，检查项可做时间 2 月 29 日 12:00，无新增闹钟。回复跨午夜仍用原基准。再试取消勾选含同一时间的另一行、两处同日同刻、未说明日期的夜间时段、带时区、改写源行、停止分析。无法验证时只显示原因，不能把未勾选行带回预览或再发一次请求。

<a id="t02"></a>

### T02 在双语对照里核对数字和占位符

**建议优先 · M · 参考 Translate Toolkit、locqa、Weblate。** 例如设备说明的「15 ms」译成「150 ms」，整段仍通顺。应让人直接跳到差异位置，同时保留译文。

- **现状。** [翻译提示](../../apps/host/src/ai/ocr.rs#L240-L267)要求保留数字和占位符。[现有启发式](../../apps/host/src/ai/ocr.rs#L115-L191)关注部分长英文段的原样返回、异常长度或重复译文。[行数据](../../apps/host/src/surface/ocr/review.rs#L40-L65)里 `source` 是原始识别文字。用户校对后，[实际送出](../../apps/host/src/surface/ocr/translate.rs#L299-L311)的是 [`permitted_text`](../../apps/host/src/surface/ocr/paragraphs.rs#L543-L560)。只在 UI 上比较两栏会把正确的人工校对报成错译。
- **交互。** 在[双语对照](../../apps/ui/src/review/reader.rs#L407-L451)的段落操作中增加「核对数字」。按「下一处」定位到同一段中的疑点，例如「核对文本 15，译文 150」「缺少 {count}」。显示核对依据为识别文字或校对后文字。保留复制、编辑和本次忽略。窄窗用可收起的行内说明。
- **边界。** 宿主只检查本次授权、翻译已完成且输入版本匹配的段落，将异常类别、次数及必要的短片段随[现有段落编号](../../apps/host/src/comparison.rs#L7-L24)更新。校验结果若增加到跨进程消息，宿主和对照窗口要同步更新，并允许旧消息只显示原有内容。先识别 `{name}`、`{0}`、`%s`、`%d`，再比较余下明确的阿拉伯数字和百分数，逐项计数。数字顺序变化不单独报错，千分位、小数分隔、拼写和单位换算有歧义时只提示复核。草稿改动后重新计算当前段。缺译、检查中断、跳过、旧译文找不到对应输入时标「未核对」。不把提示接入自动补译，不额外联网，也不对图片直译假设段落一一对应。
- **版本核对。** [重新选段](../../apps/host/src/surface/ocr/paragraphs.rs#L501-L560)会改变当前允许送出的文字。只在[确认译文实际写入](../../apps/host/src/surface/ocr/paragraphs.rs#L673-L699)时才绑定该次输入版本，[恢复人工稿](../../apps/host/src/surface/ocr/review.rs#L464-L478)时也要校验。用 15 翻译成功，改成 16 后重译失败，再恢复旧稿，应标「未核对」。
- **验收。** 识别值 `150` 被校为 `15`，译为 `15` 时无提示，译为 `150` 能定位。`{0}` 与 `{name}` 调序保留次数时不提示，漏一项或多一项分别显示。把 `5%` 译为 `5` 需要复核。跳过、改译、恢复人工译文、重新选段、迟到回复均不串段。用相同的模拟回复比较启用前后请求次数，新增检查带来的请求数应为零。

<a id="t03"></a>

### T03 两条剪贴板文字找不同，连不可见字符也能定位

**建议优先 · M · 参考 Partial Diff、ComparePlus、unicode-highlight.nvim。** 适合比较新旧通知、两个命令片段、两版报价。截图历史已有图片对比，文本的判断标准是原字符与换行。

- **现状。** [`Order`](../../apps/ui/src/clipboard/merge/draft.rs#L47-L142)按勾选顺序保存纯文本记录及来源。[详情节选](../../apps/ui/src/clipboard/sheet.rs#L14-L64)可能只展示 64 KiB，还会统一换行。用屏幕文字比较既可能遗漏尾部，也可能丢掉 CRLF 和 LF 差异。
- **交互。** 在已有多选里恰好选两条纯文本时显示「比较」。按勾选顺序标 A 和 B，允许交换。默认窄面板用上下增删行和「上处／下处」，宽面板才并排。差异用「＋／−」、文本和底色共同标记，空格、制表符、零宽空格只加可切换的显示标记。
- **边界。** 重新核验两条原件及排除规则，沿用[合并 256 KiB 总量上限](../../apps/ui/src/clipboard/merge/draft.rs#L10-L16)作为试点上界。比较只读，不要求系统剪贴板保持不变，不提前构造写入目标。分行后只细比变动处，按用户感知字符切分。对超长单行和大量重复行设置工作量上限，可降为整行差异或明确「未完成」。忽略空白视图若以后增加，要保留精确差异总数。关闭、来源变化或条目被移除时丢弃缓存。
- **验收。** 两条文字前 70 KiB 相同、只在末尾数字不同，能跳到正确位置。分辨 LF 与 CRLF、`U+00A0` 与普通空格、`U+200B` 和无字符。家庭表情与组合音标不能从中截断。对比过程系统剪贴板零写入，取消后不回填已隐藏面板。超限或任一原件不可读时绝不能显示「完全一致」。

<a id="t04"></a>

### T04 保留段落的断行修复，先看会改哪几处

**可与 T03 共用差异展示 · M · 参考 Clean Paste for Translate、AutoCorrect、Avocado。** 从 PDF 或 OCR 文本摘取一段说明，又想保留第二段和两条编号。可以把最可能需要处理的换行先标出来。

- **现状。** [划词单行复制](../../tools/paste-lab/src/bin/selection-toolbar/model.rs#L109-L119)把非空行用空格串起来。[待办手工合并两行](../../apps/ui/src/todo/import/draft.rs#L119-L144)也会插入空格。[OCR 自身](../../apps/host/src/surface/ocr/paragraphs.rs#L267-L292)已经能处理部分中日韩标点、软连字符和成段连接。增量价值在文本详情中逐处复核，避免重做 OCR 分段。
- **交互。** 从文字详情或已显示的 OCR 结果选一段，点「整理断行」。按原位置依次显示「直接接上」「用空格接上」「保留换行」，允许逐处更改、撤销和复制整理结果。划词用户可以沿用「收录」到详情，普通单行复制保持原样。
- **边界。** 原文件、剪贴板记录和识别行不改。空行、列表、缩进、制表符、代码和网址附近优先保留。中文上下文不机械插空格。行末普通连字符保留并标待定，软连字符单列。规则不删除脚注、金额、小数和角度。截断详情沿用[选段限制](../../apps/ui/src/clipboard/sheet.rs#L111-L125)，最终写入也要重核范围、来源及剪贴板。整理结果不会顺带提交给模型。
- **验收。** `系统维↵护` 可变为「系统维护」，`remote↵access` 变为 `remote access`，`USB-↵C` 保留横线。输入含 `1.`、`2.`、空行、引用号和制表符时不压成一句。对 `re-↵sign` 不自行选择 `resign`。没有确认复制时系统剪贴板和原件不变。

<a id="t05"></a>

### T05 填多栏表单时逐项复制，允许返回上一项

**先验证交互收益 · L · 参考 FlowClip、PasteQueue、CopyQ 的队列示例与维护者讨论。** 例如把工单号、主题、联系人姓名依次送到三个输入框里。合并复制会把三项粘到一起，逐项复制需要始终知道下一项是谁。

- **现状。** [合并确认](../../apps/ui/src/clipboard/merge.rs#L240-L284)会复核并一次写入，随后退出合并。[面板隐藏](../../apps/ui/src/clipboard/paste.rs#L98-L138)清理合并和旧目标。[粘贴派发](../../apps/ui/src/clipboard/paste.rs#L21-L69)核对窗口、控件、线程、进程及写入凭据。派发按键成功也无法证明外部表单接收成功。
- **交互。** 用户勾选 2 至 20 条纯文本，在预览中明确选择「逐项复制」。点击「复制第 1 项」成功后收起，用户自行粘贴。下次主动呼出面板时显示「第 2 / 3 项 · 复制」「上一项」「结束」，普通 Enter 保持原义。多行内容始终算一项。只有完成本次写入才改进度，文案只报「已复制」，不声称已填好。
- **生命周期。** 该模式独立于普通合并。收起后只暂存库标识、条目身份及版本、顺序、策略版本、进度和上次写入序号，建议闲置 90 秒即清除。不得保留展开的全文、目标窗口、焦点或过去的写入许可。重新打开时才读取当前项预览，[重新采样当前面板和剪贴板](../../apps/ui/src/clipboard/native.rs#L563-L607)，点击后重新核验并走[已有写入保护](../../apps/ui/src/clipboard/native.rs#L1080-L1124)。重新打开前系统内容已变化时标明将覆盖，预览后又变化则停下。来源被排除、记录被替换、换库、超时或退出均结束本批，不跳过缺项继续填。不开全局粘贴钩子，不发送 Tab，不模拟按键。
- **验收。** 勾选 A、B、C，第一项成功后插入外部复制 X，X 不入队也不被自动覆盖。预览 B 后改焦点或让另一程序抢占，进度停在 B。写入失败若已清空系统剪贴板，明确告知可能为空，禁止自动重试。已成功的私密写入请求跳过历史和同步，其他程序仍可能读取。用五栏合成表单与现有逐次搜索比较总耗时、回退次数和错栏数，不能更快或增加错栏就暂缓。

<a id="t06"></a>

### T06 在重复设置里预演下一次日期与提醒

**小改动优先 · S · 参考 Obsidian Tasks、Will Be Done。** 用户可以先看「我现在完成，会生成哪一项？」「推迟几天做，提醒会变吗？」

- **现状。** [重复设置](../../apps/ui/src/todo/dialogs.rs#L295-L340)说明日历和完成后间隔。[`next_due` 和 `successor`](../../apps/host/src/todo/repeat.rs#L9-L86)已处理月底、周末、漏期、提前完成和跳过。[已生成的后续任务](../../apps/host/src/todo/series.rs#L49-L75)保留原日期和内容。
- **交互和边界。** 在现有提示下补「若现在完成，下一次……」和[最早一条有效提醒](../../apps/host/src/todo/alarm.rs#L200-L211)。根据任务真实字段分别标记可做、计划、截止。没有截止不能造出截止。仅在打开或更改规则时，以当前本地分钟和任务副本运行原计算。若已有后续项，指向实际记录并标状态。若跨日后仍开着对话框，明确显示此次试算采用的本地时间，允许手动刷新。等待前置、间隔无效或越界时说明原因。不提前生成任务、不写提醒回执、不计入日历与统计，也不开新计时器。
- **验收。** 固定 2032 年 1 月 31 日到期且当日完成，每月重复预演到 2 月 29 日，下一次当日完成恢复到 3 月 31 日。完成后 3 天按完成时刻算。仅有提醒的任务预演后仍无截止。重新打开一项已有后续的任务，预演与[实际生成条件](../../apps/host/src/todo/repeat.rs#L89-L110)一致，不能再多算一项。取消对话框后任务库及提醒记录不变。

<a id="t07"></a>

### T07 复用任务模板时只填一次项目名

**按复用频率决定 · M · 参考 Espanso、QuickAdd、Modal Form。** 一套「核对甲项目材料 → 发甲项目报价 → 跟进甲项目确认」的模板，下一次希望只把「甲项目」改成「乙项目」。

- **现状。** [`make_template`](../../apps/host/src/todo/import.rs#L128-L174)保留标题、备注、清单、星标、标签、步骤和内部依赖，排除了来源及提醒。[当前点击](../../apps/ui/src/todo/dialogs.rs#L438-L456)触发使用模板，[`use_template`](../../apps/host/src/todo/import.rs#L176-L199)克隆并重映射编号后直接追加。
- **交互和边界。** 先做「填好再创建」这个独立动作。用户圈定要替换的短语，在标题和步骤的匹配列表逐条勾选，输入一次新值，预览整组，确认后一次创建。首版只做本次替换，不改原模板格式，旧 `{{名称}}` 仍是普通文字，不默认改备注或读取系统剪贴板。原来的直接创建路径保留。待证明确有高频需求后再考虑保存字段定义。无脚本、无自动日期解释、无自动通知。
- **验收。** 两个标题和一个步骤命中「甲项目」，备注及「甲项目组」同样包含这个词，未勾选处须保持不变。替换值本身含待替换词时只处理一次。任一行超长、另一窗口改了模板或目标清单不存在，保留输入且零新增。成功后编号、步骤状态和前置关系正确，可整批撤销。

<a id="t08"></a>

### T08 复制网址时选择去掉哪些参数

**有明确分享需求再试 · M · 参考 ClearURLs、normalize-url、Link Clear。** 分享带推广参数的文章，希望保留页面编号、筛选顺序和定位锚点。简单删除问号后的全部内容很容易破坏链接。

- **现状。** [剪贴板的链接分类](../../apps/ui/src/clipboard/history.rs#L204-L213)只用于识别类别。[待办网址校验](../../apps/host/src/todo/ingress.rs#L10-L33)还会校验主机和用户名等，返回原始地址。现有「复制」和「转为待办」继续保留原值。
- **交互和边界。** 只在完整单条 HTTP(S) 网址详情里给「复制时移除参数」。首版按原始参数名列出 `utm_source`、`utm_medium`、`utm_campaign`，用户勾选后预览完整副本。只删明确勾选的原串区间，不重新编码其余值、不排序、不跟随跳转、不请求网页。对有凭据、疑似签名、登录、支付、临时下载、嵌套跳转或解析歧义的地址只保留原复制。少量规则无法识别所有此类链接，也不能保证清理后仍能访问或已去除所有追踪信息。
- **验收。** 输入 `https://example.test/p?b=a%20b&utm_source=x&b=2&ref=detail#part`，只勾选 `utm_source` 后得到 `https://example.test/p?b=a%20b&b=2&ref=detail#part`。遇到重复键按出现位置逐项显示。参数值内部的相同文字不能误删。出现临时签名参数或整条已截断时不生成修改副本。取消、回到历史、转入待办均保留原值。

## 排序与暂缓条件

1. **先让已有结果更容易核对。** T01 对应近期通知场景，T02 防止译文里的数值悄悄改变。T06 可独立做。先用固定时钟和预制回复验证，避免用真实通知和付费模型评估规则。
2. **让比较和整理共用一份预览。** T03 做只读差异，T04 复用差异显示并单独核验写入。两个动作都放在用户选定内容之后，首屏和划词栏不加常驻按钮。
3. **收集需求后决定其余三项。** T07 可先用三至五步的旧模板排练。T05 只有在减少搜索和错栏时值得承担短期状态。T08 若常见分享链接需要维护大量站点例外，维持原样复制。暂缓命令脚本、全局键盘接管、自动提交、后台监视网址、独立聊天或翻译页。

本次只阅读公开材料和项目源码。文中样例是拟议验收条件，尚无可靠性、性能或生产使用率结论。没有安装或运行产品，也没有读取真实剪贴板、调用模型或操作设备。
