# 一张白板、一张长图、一段演示，从其他行业借六个动作

2026-12-27 · Windows 11 x64 · Highlighter Native 源码 `6a56739` · 16 个 GitHub 项目 · 6 项建议 · [总览](README.md)

**最值得先试的是 [F03 长图翻页标界](#f03)。** 读一张长账单，按空格后上页末尾的几行会再次出现。应用已经知道这次滚了多远，只差在两侧指一下「新内容从这里开始」。这个办法来自电子书和乐谱阅读器。白板上只画了三行字就要发给同事，优先看 [F01 裁白边](#f01)。常常在一排相似金额里找列名，优先看 [F06 行列跟读](#f06)。

**范围**　两步从用户已经打开相应内容开始算，一次选择或一次连续拖动算一步。以下都是设计假设，未开发、未实测。现状取自本仓库源码和使用说明，[最近交付记录](../progress.md#todo-transfer-setup-20261227)另列。没有实机使用频率数据，排序考虑动作能省下多少人工核对、出错能否撤回、会不会改动原始内容。所有增量均可离线完成，不新增常驻进程、硬件控制、独立页面或外部运行时。

## GitHub 样本

仅借用交互和计算方式。表内证据均链接到本次读取的上游提交，README 说明作者给出的设计，源码用于核对容易误判的细节。KOReader 也出现在 [R07](data.md#r07)，该处研究导出回链，这里研究翻页。合计按一个项目计。没有安装或运行这些项目。

| 项目 | 可核对的行为 | 对本应用的取舍 | 直接证据 |
|---|---|---|---|
| [LaTeX-Package-Repositories/pdfcrop](https://github.com/LaTeX-Package-Repositories/pdfcrop) | F01 · 文档排版。先逐页求内容边界，再移除页边空白。 | 白板只对当前选区求一次边界，无需 PDF 或 Ghostscript。 | [每页边界](https://github.com/LaTeX-Package-Repositories/pdfcrop/blob/a9a50919bb8a368920df265a84b967e534e1ac28/README.md#L24-L26) |
| [abarker/pdfCropMargins](https://github.com/abarker/pdfCropMargins) | F01 · 印前处理。渲染后找内容框，可按比例保留空白，也能跨页忽略少数页的杂点。 | 预览要显示留边结果。手写小数点可能是唯一的孤立笔画，单张白板禁用去噪。 | [留白和离群页](https://github.com/abarker/pdfCropMargins/blob/8be81c08b82998facd21f722d8877b03fcb90653/README.rst#L14-L24) |
| [rlabbe/MusicReader](https://github.com/rlabbe/MusicReader) | F01 · 乐谱阅读。检测宽边后放大有效内容，作者注明泛黄、有噪声的旧扫描件会影响效果。 | 只处理应用自产的纯白画布。不要把同一判定推广到照片、课件截图和扫描件。 | [使用情境与局限](https://github.com/rlabbe/MusicReader/blob/c460329e3b629da57f93e574189f8164fc15981d/README.md#L10-L14) |
| [qgis/QGIS](https://github.com/qgis/QGIS) | F02 · 地图标注。引线过短就不画，引线到目标、到标签分别留出距离。 | 把序号拖到空白处，线段在数字圆边与按钮目标前收笔，避免盖住两端。 | [引线长度与两端留空](https://github.com/qgis/QGIS/blob/5efa25dd9fc906ddb28d8ea76c55f960f1c8505b/src/core/callouts/qgscallout.cpp#L695-L727) |
| [Phlya/adjustText](https://github.com/Phlya/adjustText) | F02 · 科学绘图。标签移开后仍可连接指定目标，距离过短不画箭头，避免连线交叉仍属实验功能。 | 保留用户指定的落点。首版不做整图自动避让，也不移动已经确认的编号。 | [目标点与避交叉](https://github.com/Phlya/adjustText/blob/92b0397b5de118151b788d5fb35aa7272f32c0ce/adjustText/__init__.py#L515-L528)、[最短距离](https://github.com/Phlya/adjustText/blob/92b0397b5de118151b788d5fb35aa7272f32c0ce/adjustText/__init__.py#L569-L571) |
| [susielu/d3-annotation](https://github.com/susielu/d3-annotation) | F02 · 数据图注。目标位置与注释偏移量分开保存，偏移更新会重画连线。 | 线和圆随同一标注撤销，重开历史时仍能知道圆指向哪里。 | [位置和偏移](https://github.com/susielu/d3-annotation/blob/18c85b076387b99dc9a196d5bd0b9073198fab39/src/Annotation.js#L19-L32)、[更新连线](https://github.com/susielu/d3-annotation/blob/18c85b076387b99dc9a196d5bd0b9073198fab39/src/Annotation.js#L62-L67) |
| [koreader/koreader](https://github.com/koreader/koreader) | F03 · 电子书。翻页后区分重叠内容和新内容，按翻动方向改变箭头或分界线位置。 | 只在长贴图边缘短暂打标记，正文、表格线和截图颜色保持原样。 | [重叠区域绘制](https://github.com/koreader/koreader/blob/e39e2b93b1ea8440422db4faacd3e312d2b89ff3/frontend/apps/reader/modules/readerview.lua#L217-L231) |
| [famonfa/dexterity](https://github.com/famonfa/dexterity) | F03 · 演奏翻页。适应宽度时可以翻半页，保留一部分刚看过的内容。 | 保留现有翻页距离和快捷键，先让读者看清两页接在哪里。 | [半页翻动](https://github.com/famonfa/dexterity/blob/76c47aca38d135d0e322e9dc6c66b7c68609c535/README.md#L158-L160) |
| [Abhishekingle662/teleprompter](https://github.com/Abhishekingle662/teleprompter) | F03 · 提词。可设置阅读聚焦带的位置和高度。 | 借固定视线落点的提示。用户自己决定节奏，不自动滚动。 | [聚焦带](https://github.com/Abhishekingle662/teleprompter/blob/618f1e1178438896aecf45a772ce81f0bdb5557d/README.md#L44-L45) |
| [ankitects/anki](https://github.com/ankitects/anki) | F04 · 记忆自测。图像遮挡区分全部遮住、逐个揭晓和只遮一处两种方式。 | 借一次看一处的规则，在已有对照里回想整段意思。无需建立题库或保存卡片。 | [遮挡方式](https://github.com/ankitects/anki/blob/fd8bcb46cefe2f8178b28b181c06e73e36d994ec/docs-site/manual/editing.mdx#L506-L509) |
| [amngy/glossa](https://github.com/amngy/glossa) | F04 · 语言学习。逐行译文有显示、悬停去模糊和隐藏选项。 | 译文按现有段落显隐，只有主动操作才揭晓，避免指针经过时露出答案。 | [逐行翻译模式](https://github.com/amngy/glossa/blob/102930f058854ab4da6cf74cef610114ecb9dd76/docs/features.md#L20-L22) |
| [LiveSplit/livesplit-core](https://github.com/LiveSplit/livesplit-core) | F05 · 游戏速通。根据选定的比较对象计算上一段的时间差，区分进行中与已完成段。 | 只对录屏中两个已落下的标记求差，基准由用户指定。 | [组件含义](https://github.com/LiveSplit/livesplit-core/blob/77f3a1d668c2a96a914a5bf392dd4de60df2853f/src/component/previous_segment.rs#L1-L7)、[已完成段的计算入口](https://github.com/LiveSplit/livesplit-core/blob/77f3a1d668c2a96a914a5bf392dd4de60df2853f/src/component/previous_segment.rs#L138-L158) |
| [Lxkasmehl/CoachingStopwatch](https://github.com/Lxkasmehl/CoachingStopwatch) | F05 · 田径训练。分开记录总时间和单圈差，明确计时人站在哪个位置。 | 标记是用户按下时刻。片头到首标记未必是一次完整演示，不自动补成一段。 | [计时位置与圈差](https://github.com/Lxkasmehl/CoachingStopwatch/blob/d1b0d1c93536e0cd8d27b7d6b972660b8c070f9a/README.md#L9-L13) |
| [SpitFiyah/Stopwatch](https://github.com/SpitFiyah/Stopwatch) | F05 · 运动秒表。相邻圈差和最快、最慢圈分别展示。 | 只展示带正负号的时间差。讲解慢一点可能更清楚，不给快慢排名。 | [相邻圈对比](https://github.com/SpitFiyah/Stopwatch/blob/dd83405d0609f32a547573bbacdc4961c8f7c7fd/README.md#L10-L13) |
| [evanlyu/obsidian-crochet-weaver](https://github.com/evanlyu/obsidian-crochet-weaver) | F06 · 钩织图解。当前行给淡底，下一个针目的提示更明显。 | 借两级强调，读表时沿行列找表头，同时保留精确的单元格焦点。 | [当前行与针目](https://github.com/evanlyu/obsidian-crochet-weaver/blob/c29c84eecab83fcde7b808d319d9149aaef85ce8/README.md#L425-L427) |
| [KamilRizatdinov/reader_line](https://github.com/KamilRizatdinov/reader_line) | F06 · 辅助阅读。鼠标移动阅读尺，颜色、高度、透明度均可调。 | 范围缩到一个表格窗口，用选区活动端驱动。无需跟踪桌面鼠标或增加一组颜色设置。 | [阅读尺操作](https://github.com/KamilRizatdinov/reader_line/blob/98dabd1f504e0891e8b36a85f8863d17c1b7c364/README.md#L13-L15) |

## 六个动作及其失败判据

成本 S 表示在一个现有视图内增加显示逻辑，M 涉及多种状态或输出核对，L 需要改动编辑、持久化和兼容性。以下大小、时间和坐标均为建议验收用例。

<a id="f01"></a>

### F01 白板只复制写过的区域，保留一圈白边

**两步 · M**　在白板上点「紧凑复制」→ 看裁框与输出尺寸，点「复制」。适合把刚画的三步流程图贴进聊天。原来的普通复制继续按选区执行。

**现状**　[白板创建](../../apps/host/src/surface.rs#L2024-L2032)直接填纯白，初始选区是整块物理屏。现有[成品样式](../tools-guide.txt#L187-L188)能加留白。[标注重绘范围](../../apps/host/src/surface/editor/damage.rs#L65-L77)对文字和序号可扩到整行，用它推断笔迹会把大片白边留下。普通截图的[复制前检查](../../apps/host/src/surface/share.rs#L29-L38)还明确排除了白板。

**首版**　仅在白板点此动作时，对当前选区做一次[已合并笔迹、未套成品样式的渲染](../../apps/host/src/surface/dib.rs#L161-L175)。扫描 RGB 三通道中任一不等于 255 的像素，忽略 [GDI 不保证写入的第 4 字节](../../apps/host/src/surface/dib.rs#L206-L208)。向四边各扩 16 个原图像素，限制在选区内，保留所有遮挡、文字、浅色笔迹。预览注明「白底原样，不加成品样式」。空白时不发布，水印铺满导致无空白可裁时直接提示。无须逐笔扫描或重抓桌面。

**不能丢的约束**　预览是一次性的。确认前若选区、编辑内容或剪贴板有变，撤销本次输出，保留白板。复用[复制成功后再写历史的顺序](../../apps/host/src/surface.rs#L843-L876)，允许入库时只记确认过的裁后图，跳过历史仍生效。失败绝不改成复制整屏。

**验收与放弃条件**　1920 × 1080 画布上可见像素范围为横向 `[100,500)`、纵向 `[200,320)`，无样式输出应为 432 × 152。单像素浅灰小数点、贴边线条、撤销后白板和负坐标副屏分别核对。漏掉任一浅色笔画、历史出现整幅白板或预览与粘贴尺寸不同，就先保留手动框选。

<a id="f02"></a>

### F02 把截图序号拖到空白处，留一根线指回按钮

**两步 · L**　选择「序号」→ 在小按钮上按下，拖至旁边空白处松开。按钮文字仍能读到，序号指向原落点。点一下仍是原来的单个圆号。

**现状**　[Editor::begin](../../apps/host/src/surface/editor.rs#L455-L489)在按下时就递增编号并提交，开启跨截图保留还会更新共享计数。[label](../../apps/host/src/surface/editor/paint.rs#L353-L375)把圆和数字画在同一位置。现在可以另画箭头，但移动序号时要再调整另一件对象。

**首版**　一次手势只生成一个对象。按下记目标点，拖动预览圆心，抬起后再分配一次编号。未过系统拖动阈值按单击处理。圆离目标过近时省去引线，足够远时从圆边连到目标前，给按钮留一点空隙。首次放置由人决定，不自动重排。移动数字时终点保持不动，撤销或删除一起处理。遮挡仍按[既有最后绘制顺序](../../apps/host/src/surface/editor/paint.rs#L525-L542)覆盖引线。

**风险与验收**　需把连线两端纳入重绘，核对[路径约束](../../apps/host/src/surface/editor/layers.rs#L88-L118)和[历史版本、序号校验](../../apps/host/src/surface/editor/layers.rs#L126-L156)。旧图层没有端点应按原样打开，新图层在不支持的读端不得冒充可编辑的旧格式。合成 16 × 16 图标，依次单击、拖出、按 Esc 取消一次、换一张图再点击。跨图保留开启时应得到 1、2、3，取消不占号。验证移动、撤销、重做、历史重开和缩放后指向同一像素。若只能分成两个撤销步骤，或会损坏旧历史，暂缓，仍用现有序号加箭头。

<a id="f03"></a>

### F03 长图翻页时，在边缘标出上页读到哪儿

**一步 · S**　长图贴图已有焦点时，按空格或 Page Down。两侧边缘短暂出现一对小刻线，指明新内容从哪一行开始。往回翻时标新旧交界的另一侧，横向拼接则在上下边缘标出对应列。无需新增全局快捷键。

**现状**　[翻页按键](../../apps/host/src/surface/long_view.rs#L511-L524)已经每次移动窗口主轴长度的 7/8，[滚动位置](../../apps/host/src/surface/long_view.rs#L143-L161)到尾部会截断。[KOReader 的一位读者](https://github.com/koreader/koreader/discussions/11996)描述过翻页后新文字到第 11 行才出现，必须重新找起点。上游讨论也指出阅读模式会影响重叠量。这个例子提示我们在长贴图上要按实际位移算，不能硬编码 1/8。[当前绘制](../../apps/host/src/surface/long_view.rs#L336-L356)能拿到窗口尺寸、图像偏移和滚动条位置。

**首版**　使用翻页前后实际偏移差计算重叠边界。可视长度为 `H`，向前实际移动 `d` 时，从窗口起点量 `H − d`。向后实际移动 `d` 时，量 `d`。只标记仍有重叠且真的移动了的翻页，避开滚动条。连续翻页只保留最后一次提示。滚轮微调、拖动、缩放、切换穿透或窗口布局变化均清除。刻线一次性消失，不持续刷新。只画在窗口上，不改[供整图复制的位图](../../apps/host/src/surface/long_view.rs#L358-L381)。

**验收与放弃条件**　高 800，向下翻 700 时刻线在 100。距末尾只余 220，向下翻到头时刻线在 580。向上实际翻 220 时刻线在 220。已到底再翻无提示。横向、不同 DPI 和透明图都用窗口坐标核对。复制、保存前后像素应完全相同。拿连续编号清单做有无刻线的阅读对照，若末页仍指错、经常遮住字或读者跳行次数未减少，就不默认展示。

<a id="f04"></a>

### F04 双语对照先读原文，想好后只看这一段译文

**两步 · M**　已翻译的截图打开「对照」后，点「先读原文」→ 在想核对的段落点「看译文」。下一段揭晓时收起上一段。适合阅读说明书、外文报道或课程讲义，避免先扫到中文答案。

**现状**　[已有操作](../tools-guide.txt#L203-L209)包括展开原文、定位两侧、跳过、编辑与补译。[paragraph](../../apps/ui/src/review/reader.rs#L407-L471)按状态额外显示原文，译文主体仍继续绘制。切换「不译」会改变补译和复制语义，不能拿它充当遮盖。

**首版**　只改已打开对照窗的呈现。按 [Row.id 和当前翻译状态](../../apps/host/src/comparison.rs#L7-L24)记住一处揭晓位置，保留原图对照和字号。缺译、跳过、忙碌段保留真实状态，不展示假的「答案」。已手改段显示当前译文。编辑草稿未结束时不切模式。重排后按段落定位，内容更新或换图立即清掉揭晓状态。关闭时恢复原先的原文显隐设置。无新请求、无学习记录、无打分，不作隐私遮挡承诺。

**验收与放弃条件**　准备五段，分别为已译、手改、跳过、缺译和翻译中。鼠标经过、键盘定位、改变字号都不得自动揭晓。进入时清掉[原先的文本选区](../../apps/ui/src/review/text.rs#L61-L76)，自测中只允许选择可见文本，明确提示需退出再使用[复制全文](../../apps/ui/src/review.rs#L421-L446)。退出后双语复制结果和进入前一致。若仍能通过旧选区带出隐藏答案、切换导致错段或触发重译，先搁置。

<a id="f05"></a>

### F05 录完几次演示，直接比较相邻标记之间用了多久

**两步 · S**　录屏编辑器里点「标记间隔」→ 点其中一段作为基准。比如连续演示同一操作三次，在开始和每次结束时各按一次标记，回看就能知道第二次比第一次多花了多久。

**现状**　[录制时钟](../../apps/host/src/recording/markers.rs#L97-L103)只接收正在录制且未暂停的标记，[已有测试用例](../../apps/host/src/recording/markers.rs#L245-L277)体现暂停时长的扣除规则。[编辑器](../../apps/ui/src/home/recording/markers.rs#L5-L34)已有按原片时长过滤、上一个、下一个、最近标记。[使用说明](../tools-guide.txt#L109-L116)给出最多 256 个标记、已剪掉的标记仍可定位，以及现有图文步骤功能。

**首版**　在标记条旁展开一个临时列表。仅按原片有效标记的相邻时刻相减，列出「起止点、时长、与选中段之差」。先用整数毫秒相减，再统一展示精度。表头写明「原片间隔，含已剪片段，录制暂停除外」。不补起点或片尾，不改剪辑，不生成章节，不调用取帧。选择基准只改比较值，不改变当前播放位置。换项目时像[原有标记跳转](../../apps/ui/src/home/recording/markers.rs#L54-L68)一样核对标记归属，清除旧基准。

**验收与放弃条件**　原片标记落在 2.0、5.7、10.0、13.2 秒，显示 3.7、4.3、3.2 秒。选第一段后，另两段分别为 +0.6 和 −0.5 秒。剪掉中间 1 秒，这些数应保持不变。少于两个有效标记不显示入口，时间相同或逆序时拒绝该间隔，满额最多 255 段。人工按键有反应延迟，不用于测设备性能。若试用者经常把它理解为成片时长，或标记实际只记录不同事项、无可比性，保留现有跳转即可。

<a id="f06"></a>

### F06 借钩织图的跟行办法，读大表时看清行号和列名

**两步 · S**　在识别表格预览点「行列跟读」→ 点一个金额或用方向键移动焦点。沿活动格所在行列显示细线，行号和列标加重。即使相邻几行金额相同，也能沿线回看对应项目。

**现状**　[预览规则](../tools-guide.txt#L213-L216)已有拖选、整行整列、键盘扩选和导出选区。[refresh](../../apps/host/src/table/preview/grid.rs#L100-L121)已经显示选区地址、行列数与活动格内容。[paint](../../apps/host/src/table/preview/grid.rs#L286-L339)会绘制选区和焦点框，范围外的同行同列缺少延伸到行号、列标的提示。

**首版**　跟随[键盘和拖选共用的活动端](../../apps/host/src/table/preview/grid.rs#L256-L279)，仅在网格有焦点且活动格可见时画辅助线。行列提示细于选中边框，不以颜色作为唯一线索。鼠标路过不换焦点，滚出可见区就隐藏，不能把边缘格冒充当前格。仅重绘可见行列。整行、整列或全选时停用，保留既有选中色和焦点框。无需记录鼠标轨迹、推断表头含义或改变合并格。

**验收与放弃条件**　准备大于 40 行、10 列的表。点 H39，行号 39 与列标 H 应被强调。Shift 加右方向键扩到 I39，跟读指向 I39，[复制范围](../../apps/host/src/table/preview.rs#L318-L343)仍为 H39 至 I39。再测高对比度、失焦、横向滚动和公式警告。开关前后相同选区的 TSV 与导出工作簿中的值须一致。若有人误以为整行整列都会被复制，先只强调行号和列标。

## 如何取舍

1. **先试 F03、F01、F06。** 分别观察翻页时漏读或重读的行数、发出白板前手动重框的次数、宽表核对中读错行列的次数。用相同难度的两组脱敏材料交换顺序，记录额外步骤和错误，不能只比点击次数。
2. **F04、F05 按场景决定。** 先确认用户确实想先自行理解原文，或会在一次录制里连续做几次相同演示。缺少这些需求时，不往对照栏、标记条再加常驻按钮。
3. **F02 先验证手势，再定是否改图层。** 在同一组合成截图上比较「先放序号再画箭头」与拖出引线。若按钮可读性和返工次数没有改善，历史兼容与编号成本不值得承担。

六项均不要求改动截图采集、表格识别、翻译模型或视频编码。F03 与长图 PDF 分页、F05 与剪辑后章节时间、F06 与两张表按键比较各自独立，可以分开验证。
