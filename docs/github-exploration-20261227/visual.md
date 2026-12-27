# 截图、贴图与录屏还能省掉哪些手工步骤

2026-12-27 · Highlighter Native · Windows 11 x64 · [总览](README.md)

**先解决两种交付问题。**  一张长截图放进 A4 后看不清，几张操作截图分开发又容易讲错顺序。建议让截图历史里的一张图可以分页，多张图可以合成一张编号说明图。两者都用本机已有的合成成品，沿用原有「导出 PDF」和勾选流程。若只安排一项小改动，优先尝试在取色时比较两点对比度。

**调研边界。**  对照本地 `6a56739` 和 [0.9.4.8 交付记录](../handoff.md#latest-build)。从该包源码 `86f641d` 到本次基线，变化集中于待办和文档，本篇所引截图、贴图和录屏源码相同。已核对 [12 月 24 日](../experience-20261224/development-plan.md)、[25 日](../experience-20261225/development-plan.md)、[26 日](../experience-20261226/development-plan.md) 三轮计划及 [使用说明](../tools-guide.txt)。下列九项均为提案。数字来自源码常量、合成算例或建议上限，未启动产品或上游程序，未核验实机表现。

## 22 个项目分别解决了什么

只取公开可查的操作和机制。表末链接固定到检阅的提交，源码用来核对算法和状态，README 用来核对公开描述。上游用户反馈单列为场景线索，不能据此推定本项目出现同样问题。没有把任何新依赖、外部服务或第三方代码纳入工程。

| 仓库 | 领域 | 上游可核实的做法 | 取舍 | 证据 |
|---|---|---|---|---|
| [ciromattia/kcc](https://github.com/ciromattia/kcc) | 漫画电子书 | 以灰度边缘和连续条带找分格，再处理高度超限的大格。 | V01 借分界检测。长截图记录须逐行保真，不套用漫画裁白或重复画面。 | [分格与超高处理](https://github.com/ciromattia/kcc/blob/0afad22278bdd16fe9cbbcf302fffee3034cb9bb/kindlecomicconverter/comic2panel.py#L111-L175) |
| [Aeonss/StitchTool](https://github.com/Aeonss/StitchTool) | 条漫制作 | 横纵切图，红线预览，按空白区域建议切点。 | V01 只让用户复核具体切口，保留手调。无须引入放大和去噪模型。 | [分割预览](https://github.com/Aeonss/StitchTool/blob/930e80bfb7d0b754cb1e69ff5372997f802185c1/README.md#L22-L29) |
| [jeffrey361/longimage-split](https://github.com/jeffrey361/longimage-split) | 网页长图整理 | 同时统计相邻像素差和接近行均值的像素比例，找连续平坦行。 | V01 深色背景参与候选，少量竖线不应使整行失效。无需再造一套拆图窗口。 | [平坦行计算](https://github.com/jeffrey361/longimage-split/blob/1f5b12f5554a44c6c76293a31a4ebec28dc608b1/split_modules.py#L57-L140) |
| [yeahhe365/LongImg-Splitter](https://github.com/yeahhe365/LongImg-Splitter) | 长图排版 | 按页面高度切分长图，在本地输出多页 PDF。 | V01 直接借最终交付形式。已有 PDF 写入器，免放浏览器和脚本引擎进安装包。 | [页面切分与导出](https://github.com/yeahhe365/LongImg-Splitter/blob/e728286bac77ace6486ab636d8d345905ec41553/README.md#L7-L18) |
| [aldiiwan/fotoindex](https://github.com/aldiiwan/fotoindex) | 摄影编目 | 按原比例制作有编号的接触印样，错误有占位。作者明示仍是命令行原型。 | V02 借编号和占位核对。只处理用户勾选的图，不扫描目录或附带照片清单。 | [原型范围](https://github.com/aldiiwan/fotoindex/blob/c76964124fca772bd9edd856282273ff5f26c835/README.md#L13-L22) |
| [ImageMagick/ImageMagick](https://github.com/ImageMagick/ImageMagick) | 图片排版 | 按图片数和指定的行列参数计算缩略图网格。 | V02 预览和成品共用同一组格子坐标，不增加外部命令依赖。 | [拼图几何](https://github.com/ImageMagick/ImageMagick/blob/f94ad09d0e124df26335c211adaf0977370a3d3d/MagickCore/montage.c#L251-L288) |
| [darktable-org/darktable](https://github.com/darktable-org/darktable) | 摄影选片 | 既可单独放大指针下的图，也可对全组选片切换适应大小与放大。 | V02 在合图预览点一格核对文字，返回仍在原位置。无需常驻第二套图库。 | [单图与整组缩放](https://github.com/darktable-org/darktable/blob/45980b69bf45617097508ffc25bb575b0199b0e1/src/dtgtk/culling.c#L555-L611) |
| [mapbox/pixelmatch](https://github.com/mapbox/pixelmatch) | 图像回归测试 | 在快速相等检查和正式逐像素计算中都跳过被排除的像素。 | V03 保持两个阶段判定一致。用少数矩形表达，无须拿整张位图作掩码。 | [两条比较路径](https://github.com/mapbox/pixelmatch/blob/40558aa7a835ce822771b564c88b644b455627df/index.js#L54-L92) |
| [dmtrKovalenko/odiff](https://github.com/dmtrKovalenko/odiff) | 命令行图像比较 | 矩形排除区、颜色阈值和抗锯齿处理彼此独立。 | V03 首版只做用户指定的矩形，保住精确查单像素的用途。 | [比较选项](https://github.com/dmtrKovalenko/odiff/blob/1fccc46a5d7672df967971b98b3aae47cb0bd67a/README.md#L171-L190) |
| [garris/BackstopJS](https://github.com/garris/BackstopJS) | 网页视觉测试 | 可隐藏节点并保留布局，也可移除节点让页面重排。 | V03 已截好的图没有网页节点信息，仅排除坐标范围，不能删除后挤压画面。 | [隐藏与移除](https://github.com/garris/BackstopJS/blob/a11d3657788bbffebd7a2b2eb5212006696afbff/README.md#L177-L185) |
| [rbreu/beeref](https://github.com/rbreu/beeref) | 画师参考板 | 按图片现有坐标排序，计算带间距的横排或竖排，把整次调整放进撤销栈。 | V04 只移动普通贴图窗口，按组记住上一次位置，不引入无限画布。 | [排序、移动与撤销](https://github.com/rbreu/beeref/blob/caed5c38016c9efea05f78d3f60178e0ba878cd4/beeref/scene.py#L193-L234) |
| [ThePacielloGroup/CCAe](https://github.com/ThePacielloGroup/CCAe) | 无障碍检查 | 取色、手输颜色、前景透明度和对比度参考并存。 | V05 保留两点颜色和比值，明确截图取样限制。暂缓色盲模拟和透明层反推。 | [功能说明](https://github.com/ThePacielloGroup/CCAe/blob/c0351270c0e7192ebdb212e364007bebba4f9897/README.md#L15-L19) |
| [Bluegrams/ScreenRuler](https://github.com/Bluegrams/ScreenRuler) | 屏幕量尺 | 二维与单轴尺、标线、键盘精调、角度和多单位换算。 | V06 只给截图源像素的两点差值。屏幕物理长度需校准，暂缓。 | [标线与精调](https://github.com/Bluegrams/ScreenRuler/blob/4f6460f37464be27f845d69650e393017a33fd56/README.md#L22-L40) |
| [WyattBlue/auto-editor](https://github.com/WyattBlue/auto-editor) | 视频粗剪 | 可以组合声音和运动判据，并在保留区间两侧留出余量。 | V07 给无声操作、静态讲解都留机会，初次只建议、不自动删除。 | [组合检测与留白](https://github.com/WyattBlue/auto-editor/blob/cd030c3e546493e2725697fd091b62e869eeba1e/README.md#L26-L61) |
| [jiaaro/pydub](https://github.com/jiaaro/pydub) | 声音切分 | 为说话片段补静音边缘，处理补出的两段相互重叠的情况。 | V07 对齐已有的 180 毫秒余量，还要核对多个切口间的极短声音。 | [静音边缘处理](https://github.com/jiaaro/pydub/blob/505ea50a17ce31e548137ea3b3dab425a3de05b5/pydub/silence.py#L112-L161) |
| [FFmpeg/FFmpeg](https://github.com/FFmpeg/FFmpeg) | 媒体处理 | 画面冻结检测提供时间事件。音频静音可单独检测。 | V07 沿用现有两个检测器，不新增随包组件。V09 可参考章节格式，首版只复制文本。 | [画面冻结](https://github.com/FFmpeg/FFmpeg/blob/4bb39122545d627f11db62ff3fb503c1d27218aa/doc/filters.texi#L15170-L15191) · [静音](https://github.com/FFmpeg/FFmpeg/blob/4bb39122545d627f11db62ff3fb503c1d27218aa/doc/filters.texi#L6486-L6505) · [章节时间基准](https://github.com/FFmpeg/FFmpeg/blob/4bb39122545d627f11db62ff3fb503c1d27218aa/doc/metadata.texi#L25-L42) |
| [audacity/audacity](https://github.com/audacity/audacity) | 音频编辑 | 分别跟踪短期峰值、保持峰值与削波提示。 | V08 录制时先展示最近的输入变化，拒绝把单次峰值标成持续削波。 | [电平更新](https://github.com/audacity/audacity/blob/f29cf3d9220dcf8fd053c54064fdd70976bc57d9/au3/src/widgets/MeterPanel.cpp#L943-L993) |
| [GStreamer/gstreamer](https://github.com/GStreamer/gstreamer) | 媒体管线 | 分时段发送各声道的峰值、衰减峰值等摘要。 | V08 给界面读少量汇总数字，不向主界面传输采样数据。 | [电平消息](https://github.com/GStreamer/gstreamer/blob/7f9690e328a7510795e473ec0b309a97660a0abb/subprojects/gst-plugins-good/gst/level/gstlevel.c#L23-L44) |
| [mifi/lossless-cut](https://github.com/mifi/lossless-cut) | 视频剪辑 | 片段、标记与章节可以导入导出。 | V09 先做剪后时间文本，免解码。暂缓改写视频容器和建立新的项目格式。 | [章节与标记](https://github.com/mifi/lossless-cut/blob/89a3d70d40ef6deaae8b7e72c283917b2289374e/README.md#L33-L44) |
| [ApeCodeAI/vmarker](https://github.com/ApeCodeAI/vmarker) | 字幕与章节包装 | 从 SRT 制作可叠加的章节条，支持按固定时间间隔划分。 | V09 沿用人工标记，只生成文本目录。自动分章和画面包装的收益尚不明确。 | [章节条](https://github.com/ApeCodeAI/vmarker/blob/501dc0a36e4bac75808f35c34d5db9750fb3a159/README.md#L85-L101) |
| [DmytroVasin/DrawPen](https://github.com/DmytroVasin/DrawPen) | 演示批注 | 支持淡出笔、荧光笔和激光笔。 | 暂缓。现有录制标注已能讲解，瞬时笔迹还要区分屏幕已消失和视频已录入。 | [演示笔快捷键](https://github.com/DmytroVasin/DrawPen/blob/022a688b0ea2acff50d4510a01d2c890844ed576/README.md#L65-L76) |
| [HoijunKim/gifly](https://github.com/HoijunKim/gifly) | 动图转换 | 可指定体积目标，生成之前显示体积估计。 | 暂缓。应先核算分段试编码时间和复杂画面的估算误差，不承诺一次满足上限。 | [导出设置](https://github.com/HoijunKim/gifly/blob/9da3a75bef84c60a2b2a3db362227e2ca7b7d81b/README.md#L43-L52) |

## 值得验证的九项改动

成本是相对工作量。S 表示局部状态、显示和计算，M 涉及多个模块、异步作业或输出文件，L 会碰到实时采集和多种设备格式。验收样本应优先用合成数据，另行授权后再操作实机。

<a id="v01"></a>

### V01 竖长图按内容分页导出 PDF

**M · 建议先做。**  把长网页、工单或聊天记录打印出来时，整张按页缩小会损失可读性。[PDF 写入器](../../apps/host/src/surface/export/pdf.rs#L24-L46)用页面宽高可容纳的较小比例，批量导出还限制放大。[历史输出](../../apps/host/src/surface/export/pdf.rs#L129-L152)对每个条目调用一次 `page`。已有的[智能拆图](../../apps/ui/src/split/geometry.rs#L13-L129)能找平坦行、识字并避开文字框，但拆成一批 PNG 后，用户仍要自己排版。

**入口与去重。**  [长截图面板](../../apps/host/src/surface/long.rs#L22-L35)保留复制、贴图和保存 PNG。[智能拆图的输出](../../apps/ui/src/split/view.rs#L572-L624)仍然是一批 PNG。[普通工具栏的单图 PDF](../../apps/host/src/surface/export/pdf.rs#L113-L127)继续把一张画布放一页。[历史里的导出 PDF](../../apps/ui/src/home/shots/view.rs#L716-L725)已有单选和多选，保持多选时一图一页。**只有历史单选竖长图时，才增加一图多页**。未入历史或主动跳过历史的长图不在首版范围，不能为了分页强行入库。

**交互。**  截图历史只选一张竖长图 → 导出 PDF → 选「按宽分页」。并列给出「整图 1 页」和试排页数，默认保留现有整图。预览每处页尾和下一页页首，优先展示切到文字或未找到留白的地方。分界线可拖动，调整后重新计算下方页码。分页只改变导出副本。

**为什么值得做。**  假设一张 1,080 × 14,040 的图，按现有 A4 纵向 595.28 × 841.89 pt、无页边距换算，一段 16 像素高的内容整张缩印时仅高 **0.96 pt**。按宽铺满后约 **8.82 pt**，每页最多容纳 1,527 行像素，固定高度共 10 页。实际避开文字可能增加页数。这个例子比较的是图像在纸上的几何尺寸，没有测量阅读速度。

**必须固定纸张和缩放规则。** [隔离写入验证](evidence.md#pdf)的 10 页、11 页均能按像素还原原图。但首个分段只有 800 像素高时，直接沿用批量导出会选择横向，导致后续页缩小。原图宽 540 时还会受不放大限制。先固定纵纸，再按全图宽度计算一次缩放。窄图明确说明放大不增加清晰度，保留整图选项。

**首版边界。**  仅复用拆图的候选逻辑。[拆图](../../apps/ui/src/split.rs#L25-L49)持有整图并制作长边不超过 2048 的预览，[识字成功](../../apps/ui/src/split/geometry.rs#L13-L43)也可能得不到任何文字框。分页改用有界预扫，临近切线才读原分辨率小片。无 OCR 或没有有效文字框时按平坦行推荐并标记待核对。见[页尺寸复核](evidence.md#pdf)。每页在可容纳高度以内向前找切口，保持全卷同一缩放。若整段没有安全位置，请用户确认切线。先限制一张、一个纵向卷、最多 50 页，超出时可改用整图或已有拆图。[批量写入](../../apps/host/src/surface/gallery/pdf_batch.rs#L54-L100)按条目计分卷和成功数，需要给新路径单独核对页数。利用 [`Item::rgb_rows`](../../apps/host/src/surface/gallery/rows.rs#L5-L85)顺序消费成品，切口处结束上页再写下页，避免每页从头解码或整图常驻。文档保存失败保留预览，不写回历史或索引。

**验收。**  用带连续行号的浅色网页、深色终端、全高表格和白底透明 PNG。每一页覆盖区间首尾相接，重新拼回后无漏行、乱序和重复，最后一页和第一页同宽同比例。禁用识字、换目录、源图被换、手动取消和第 51 页均有明确退路。继续回归原有多图 51 页分卷。

<a id="v02"></a>

### V02 多张截图拼成一张编号说明图

**M · 与 V01 共用文件检查和预览。**  报错、操作顺序、调参前后经常需要同时看几张图。现有[历史勾选](../../apps/ui/src/home/shots.rs#L687-L693)按列表顺序取出条目，[核对 PDF 页序](../../apps/ui/src/home/shots/pdf.rs#L26-L114)能调序和移除。摄影接触印样给这里的启发是用编号把「看第 3 张」变成一张图里找得到的步骤。

**交互。**  勾选 2–9 张 →「导出选中项」旁的下拉菜单 →「拼成一张」。原按钮仍可整批导出。默认沿用列表顺序和最新合成版本，标出图号、版本。提供单列、双列和网格，保留原比例，允许上移、下移、移除、关闭编号。点击某格核对成品中的小字，再返回原位置。只在确认后另存为纯像素 PNG。首版不做任意贴纸、自由排版或 AI 文案。

**防错与资源。**  用户先看到最终画面的缩放比例和像素尺寸。编号放在边距，不盖住内容。按 [`same_file`](../../apps/host/src/surface/gallery.rs#L274-L296) 的语义绑定所见版本，源项变化后要求重新核对。只读合成 PNG，禁带历史编辑底图、路径、标签和识字内容。输出先试限 2,400 × 3,000，单张 RGBA 结果约 27.5 MiB，另计解码和编码工作区。逐张处理，不能先解码九张原图。超长条目缩得太小时明确建议分页或单张发送。

**验收。**  选横图、竖图、透明图各一张，调成 3、1、2 后输出。检查图号、上下留白和预览一致，图中文字、遮挡与对应合成版本一致。某张损坏时只能主动移除或取消，不能悄悄少一张。目录不可写时保留顺序，重复导出不意外覆盖，导出后图库顺序和选中项不变。

<a id="v03"></a>

### V03 找不同时临时忽略动态区域

**M · 适合界面复核、表单和仪表盘。**  当前[逐行比较](../../apps/host/src/surface/gallery/comparison/difference.rs#L28-L66)已经按原尺寸成品查差异，能逐处跳转。每次对比时间、头像动画或实时图表时，这些已知变化也会被定位。[pixelmatch 的矩形排除需求](https://github.com/mapbox/pixelmatch/issues/9)提供了一个更可控的做法。

**交互。**  同尺寸双图 → 找不同 →「本次忽略」。在一侧框出时钟，另一侧同步显示斜线区，顶部一直标明「已忽略 1 处」。可撤回最后一处或「重新检查全部」。没有结果时提示「未忽略区域未见差异」。覆盖整图时要求缩小范围，不显示「两图相同」。忽略区不遮挡输出、更不保护隐私。关闭或换版本就清空。

**关键细节。**  [`Blocks::scan`](../../apps/host/src/surface/gallery/comparison/difference.rs#L98-L117)一块 16 × 16 只记录首个差异。如果先取首个再过滤，区内的时钟会让同块区外的错误消失。应在找首个差异之前逐像素排除，仍用现有白底合成，不降低颜色精度。首版至多 8 个矩形，逐行合并区间即可。在[现有尺寸上限](../tools-guide.txt#L263-L265) 16,777,216 像素下，这样能避免一张每像素一字节、最大 16 MiB 的掩码。改框时沿用[取消与过期回复检查](../../apps/ui/src/home/shots/compare/difference.rs#L94-L130)。

**验收。**  同块中只改两点，先改 (2, 2)、再改 (12, 2)，忽略左上角 8 × 8 后仍须定位后者。覆盖重叠矩形、缩放平移、透明边、超过 512 处、换版本和快速关闭重开。清空忽略区后首个坐标与未加规则时一致。

<a id="v04"></a>

### V04 贴图组一键排齐，并可还原位置

**M · 保留单张穿透。**  已有[贴图编组菜单](../../apps/host/src/surface/pin/group/menu.rs#L31-L103)和[拖动联动](../../apps/host/src/surface/pin/group.rs#L114-L141)，作用是保留原相对位置。若几张图一开始互相遮住，拖动整组仍会遮住。[BeeRef 的排图操作](https://github.com/rbreu/beeref/blob/caed5c38016c9efea05f78d3f60178e0ba878cd4/beeref/scene.py#L193-L234)和[用户对参考线的需求](https://github.com/rbreu/beeref/issues/129)可拆成一次性动作。

**交互。**  在组内任意普通贴图上右击 → 贴图编组 →「横向排齐」或「纵向排齐」。先按原空间顺序排序，同坐标按稳定标识排序。围绕当前组中心排列，等间距、保持原缩放。同一菜单提供「还原上次排齐」，只记本次会话的成员标识与位置。

**首版边界。**  只整理同屏、可交互且都能放进工作区的整组。穿透、隐藏、识字交互、重标、长图或实时跟随状态下，说明哪类成员暂时不可整理，不偷偷解除穿透。放不下时给出另一方向的建议，不擅自缩放或挪到另一屏。[成员校验](../../apps/host/src/surface/pin/group.rs#L57-L87)和[窗口移动](../../apps/host/src/surface/pin/motion.rs#L42-L64)可以复用。排布时避免成员再次触发整组跟随。若只移动了一部分，尝试还原仍有效的成员，明确提示未能还原的数量。

**验收。**  三张不同尺寸贴图在左侧负坐标副屏排齐后再还原，位置与原来一致，透明度、穿透、原区域重截和复制像素不变。中途关闭、手动移动、改变缩放、解散组或拔屏都要让旧还原记录失效。窗口句柄被复用时不得移动其他窗口。

<a id="v05"></a>

### V05 取色时比较两点对比度

**S · 低成本试点。**  现有[取色事件](../../apps/host/src/surface.rs#L1229-L1243)把鼠标映射到源图，[提示](../../apps/host/src/surface/editor/toolbar.rs#L1214-L1230)显示 HEX 和 RGB，Enter 复制当前颜色。现在检查一行灰字要先记下两个颜色，再到外部计算。

**交互。**  在普通静态截图的「取色」里选「比较两点」，点一次锁定字色，移动查看背景，第二次点击固定两色和比值。保留 Enter 复制当前 HEX，另给「复制两色与比值」。Esc 先退出比较。首版只对未标注选区开放，避免把底图颜色误认为带遮挡、文字或半透明标注的成品颜色。重选或切换工具时丢弃两个坐标。

**边界。**  按 sRGB 假设计算相对亮度，显示「截图像素估算」。可以给普通文本 4.5∶1、大号文本 3∶1 两条参考线。截图无法可靠判断字体大小、背景变化和字形抗锯齿前的颜色，不给整页合规结论。[W3C 对比度说明](https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html)明确阈值比较不能先四舍五入，也说明字形取样的局限。[CCA 外接屏取样偏移报告](https://github.com/ThePacielloGroup/CCAe/issues/54)适合转成多屏测试。

**验收。**  合成纯色测试黑白为 21∶1，同色 1∶1。白底 `#E01E80` 约 4.499803∶1，不能因显示为 4.50 就提示达到 4.5。临界时补小数位或直接显示「略低于 4.5」。换缩放比例、负坐标屏、点击工具栏和 Esc 不应错采、覆盖剪贴板或写历史。

<a id="v06"></a>

### V06 在冻结画面量两个边缘的间距

**S · 可与 V05 共用取点状态。**  [现有放大镜和选区微调](../../apps/host/src/surface/precision.rs#L1-L76)按位图物理像素处理，选区宽高可以帮助估算尺寸。要量图标到文字的间距，反复重框会丢掉正在核对的范围。

**交互。**  在「更多」中进入一次性「量间距」，用放大镜依次选两点，显示水平差、垂直差和直线距离。方向键只在此模式下微移活动端点，退出恢复原职责。取色关闭时仍可使用测量。两边共用坐标换算即可，无须把量尺和取色混在一个按钮里。

**首版边界与验收。**  只量一张普通静态截图，数值单位明确为原图 px，不推断 CSS px、逻辑单位和厘米。[ScreenRuler 的缩放与校准讨论](https://github.com/Bluegrams/ScreenRuler/issues/52)说明了后两者的额外条件。端点 (8, 15) 与 (11, 19) 水平差 3、垂直差 4、间距 5 px，同一点间距 0。提示写明按坐标差计算，避免把包含首尾的 4 列像素误报为 4 px 间距。反向点选、100% / 150% 缩放、Esc 撤回、手柄与工具栏重叠都不能改变原选区或把标尺写进图里。若取点交互与现有画布手势冲突，先只上 V05。

<a id="v07"></a>

### V07 静音且画面静止时才建议剪掉停顿

**M · 录屏方向优先。**  录教程时，讲解幻灯片常常有声音没动作，演示拖动步骤则有动作没声音。[Auto-Editor 的教程作者](https://github.com/WyattBlue/auto-editor/issues/338)明确描述过第二种需求，也有[切掉词尾的反馈](https://github.com/WyattBlue/auto-editor/issues/582)。本项目[已有两种分析](../../apps/host/src/recording/projects.rs#L1347-L1452)，静帧逐段建议，静音分析在状态未变化时会走 [`Cut::SkipAll`](../../apps/ui/src/home/recording.rs#L1030-L1099)。两者分开使用，各有盲区。

**交互。**  在现有空闲分析里增加「只找无声且静止的部分」。按需串行分析原片，得到候选列表，逐条预听切口两侧、显示预计省下的时长。默认不选，勾选后一次应用、一次撤销。保留已有单项入口。无原片音轨、缺少滤镜、取消、超时或中途换项目都不自动改用另一个判据。

**关键细节。**  [当前列表](../../apps/ui/src/home/recording/editor.rs#L492-L527)显示与保留片段有交集的原片区间，最多 20 行。新模式明确标「原片时间」，在这个坐标系中取原始静音区间、静止区间和当前保留片段的交集，再给每个候选两端留 180 毫秒，优先只列交集本身持续至少 2 秒的部分。若与用户标记、文字标注或放大效果相交则先跳过。原片声音和编辑后试听可能不同，核对页注明检测依据。现有 [`silent_pauses`](../../apps/host/src/recording/projects.rs#L1314-L1342)会合并相隔不超过 250 毫秒的静音区，然后保留两端余量、截取前 60 段。新模式改在合并与截断之前求交，不合并检测器已分开的区间，也不要重复扣余量。首版每页 20 条，最多保留 60 个有效候选，超过时标明截断和未检查范围。预计省时按选中后实际减少的保留时长计算。剪后章节时间见 [V09](#v09)。

**声音边界。** [原片分析](../../apps/host/src/recording/projects.rs#L1370-L1392)用首条音频流和 −35 dB 阈值，不能保证检出每个短音。预听走[现有预览](../../apps/ui/src/home/recording/audio.rs#L141-L167)和[分轨策略](../../apps/host/src/recording/tracks.rs#L68-L92)。静音仍静音，分轨缺失需先确认，不得擅自播放原混音。

**短提示音的合成复核。**  设原片 7 秒，静音检测器给出 [1,000, 3,200) 和 [3,400, 6,000) 毫秒，两段之间是 200 毫秒提示音。[隔离调用现有函数](evidence.md#silence)，合并后建议移除 [1,180, 5,820)，提示音也落在移除范围。若画面全静止且两段分别保留余量，建议应为 [1,180, 3,020) 和 [3,580, 5,820)，中间会留下 560 毫秒。旧逻辑可能有意略过瞬态噪声，建议仅在新模式保留间隙。这个算例从检测器返回的时间开始，没有运行 FFmpeg 或复现音频故障。

**验收。**  合成 12 秒，前四秒无声操作，中四秒静态讲解，最后四秒安静等待，假设检测边界恰好落在 4、8 秒。只列出原片 8.18–11.82 秒，共 3.64 秒。若原先已剪去开头 2 秒，列表仍用这个原片区间，对应当前剪辑的 6.18–9.82 秒。再用检测器已识别出的 0.2 秒提示音间隙或 10 秒处的标记，不能一次删掉整个等待段。按 [`Timeline::subtract` 的最短片段规则](../../apps/ui/src/home/recording/timeline.rs#L135-L218)模拟实际剪辑，若额外吞掉未选残片、超 20 段或删空，阻止此次应用。求交前后的编辑版本必须一致。静帧检测可能漏掉小光标的运动，逐段预览必须保留。

<a id="v08"></a>

### V08 在录制控制条查看每条音轨是否有输入

**L · 先验证代价。**  [检查麦克风](../../apps/host/src/recording/audio.rs#L277-L310)已有五秒测量，适合录前检查。[控制条](../../apps/host/src/recording/controls.rs#L237-L270)能区分系统声、应用声、麦克风、静音和错误。录到一半时仍难直接看出自己说话有没有进入当前音轨。

**交互。**  在控制条「更多」里展开「查看输入」。每条已启用的轨道旁显示一个短条和文字，区分「有信号」「本段安静」「已静音」「暂停」「暂无数据」「音轨中断」。静音或无数据不能冒充零电平。只说明输入信号，不能承诺成片无失真或每句话均录入。关闭面板即停止额外计算，错误和磁盘告警优先显示。

**工程取舍。**  复用[实际录制时接受的数据包](../../apps/host/src/recording/audio.rs#L523-L581)，先走现有暂停、恢复时间戳和静音检查，再计算摘要。不再申请设备、不监听其他声音、不保存第二份数据，不为每包通知主窗。沿用[控制条刷新](../../apps/host/src/recording/controls.rs#L624-L683)和 [125 毫秒定时器](../../apps/host/src/recording/controls.rs#L987-L993)。[应用声是指定 PCM，系统声和麦克风取设备混音格式](../../apps/host/src/recording/audio/route.rs#L88-L128)，不允许把全部数据当作 16 位。先支持可验证的 PCM16 和浮点 32 位，未知格式显示「暂不支持测量」，录制照常。不要把峰值直接标为音质问题，可参考 [Audacity 的保持和重置反馈](https://github.com/audacity/audacity/issues/5256)。

**验收。**  合成两轨交替出现零值和接近满幅的输入，插入暂停、静音、丢包、旧包迟到及未知格式。各轨互不串扰，暂停或静音后旧峰值不再跳动。分别记录开启前后音频包处理时间 P95、写入字节数、界面刷新次数和丢包计数。若测量阻塞写入或引入丢包则撤回该方案。真实麦克风、进程声源隔离和声画同步留待授权实测。

<a id="v09"></a>

### V09 复制剪辑后的章节时间

**S · 适合教程、评审录像。**  现有[标记跳转](../../apps/ui/src/home/recording/markers.rs#L5-L37)按原片时间，[整理图文步骤](../../apps/ui/src/home/recording/steps.rs#L10-L34)还允许手动加入剪掉的标记。把这些原始时间直接当成成片目录，会在第一次裁剪后指向不同内容。[LosslessCut 的章节偏移报告](https://github.com/mifi/lossless-cut/issues/2646)值得用作边界提醒。

**交互。**  在标记条旁点「复制章节时间」。预览两列「原片 → 当前剪辑」，标明跳过几个已剪掉的标记。默认标题用「章节 01」等编号，可在本次预览改名。确认后只复制带毫秒的纯文本时间与标题，不取帧、不上传、不改写原片或项目。不替用户补一个虚构的开场章。若剪辑又变了，重新核对。

**时间计算与验收。**  沿用 [`Clip::contains` 和 `kept_before`](../../apps/host/src/recording/media.rs#L13-L60) 的左闭右开区间。先排除被剪掉的标记，再累加该点以前的保留时长。这样不会把整段被剪掉的标记都堆在下一个切口。保留原片 [2, 6) 和 [9, 13) 秒，标记 2、5、6、8、9、11、13 秒，应只输出 0、3、4、6 秒，跳过 3 项。验证撤销与重做、相邻切口、小时以上、无保留标记和同秒多点。此值描述当前剪辑时间线，[导出按帧与音频采样取舍](../../apps/host/src/recording/media.rs#L320-L345)，不承诺任意播放器逐帧一致。

## 如何安排验证，避免增加常驻负担

1. **先做纸面和离线样本。**  V01、V02 共用同一套失效文件与缩放样本。V03 先做部分覆盖同一块的反例。V05、V06 在同一张带坐标格和已知色块的合成图上验证。V09 只需区间算例。所有功能由用户触发，不扫描闲置图库，不加托盘项目和默认全局快捷键。
2. **再看使用价值。**  把同一份合成工单分别导出为整图与分页 PDF，记录人工纠正切口次数、读错行数和最终页数。用六张图讲同一个问题，记录生成、调序、返工与测试者找到指定步骤的时间。对比动态界面时额外统计真正错误被漏掉的次数。若小字或遮挡失真、区外差异漏报，停止推进对应功能。
3. **录制单独验收。**  优先 V07 与 V09，V08 必须有独立性能对照。备选的淡出笔与 GIF 目标体积留待具体需求出现。已有标记、静帧分析、局部放大、重新取帧、按轨静音、动态图导出继续保留。首版不再增设常驻录音进程、自动扫描素材、云端字幕和完整多轨编辑器。
