# 从表格、文献、计算器和维护工具借来的 12 个做法

2026-12-27 · [总览](README.md) · [隔离试验](evidence.md) · 基线 `6a56739`

**先保住内容，再提高效率。** 有数据遗漏风险的地方先给明确反馈。新的操作尽量只在选中相应内容时出现。下面把上游项目做过什么、我们建议怎样改分开列出。项目链接便于探索，证据链接指向所读文件的固定提交。对照仓库默认分支与固定提交的文件标识，确保所引段落来自同一份文件。Logseq 的产品和文档按一个工具计。

## 项目样本

### 清理数据与核对账表

| 项目 | 可核对的机制 | 借鉴与取舍 | 直接证据 |
|---|---|---|---|
| [saulpw/visidata](https://github.com/saulpw/visidata) | R01 · 列频率表能从一个值回到所有对应源行。 | 点「2 个空值」就跳到相关格，避免盯着整页查。 | [频率回选](https://github.com/saulpw/visidata/blob/42737ee3825e9c52bde286f26c93ec56de4862a3/visidata/freqtbl.py#L42-L68) |
| [OpenRefine/OpenRefine](https://github.com/OpenRefine/OpenRefine) | R01 · 相似值分组后可勾选、编辑再合并。 | 形似编号只列为候选，禁止把 0 与 O 批量改成同一值。 | [分组复核](https://github.com/OpenRefine/OpenRefine/blob/c4ba2e0a7b6483409e493168dd062ab326cf84f5/main/webapp/modules/core/scripts/dialogs/clustering-dialog.js#L304-L335)、[应用按钮](https://github.com/OpenRefine/OpenRefine/blob/c4ba2e0a7b6483409e493168dd062ab326cf84f5/main/webapp/modules/core/scripts/dialogs/clustering-dialog.js#L156-L176) |
| [dathere/qsv](https://github.com/dathere/qsv) | R01 · 能单独识别 NULL、N/A 一类缺失占位。 | 把原样文本、空单元格、推断缺失三者分开。 | [缺失占位](https://github.com/dathere/qsv/blob/bbbba8dd4abe41be5181f0b312d41b7585ecb308/README.md#L39) |
| [YS-L/csvlens](https://github.com/YS-L/csvlens) | R01 · 可按当前格标亮同值行、切换行列与单格、标记行。 | 沿用现有选择方式，增加逐处定位，不塞进电子表格编辑器。 | [网格操作](https://github.com/YS-L/csvlens/blob/def89aff7c882d4cef6b56051c992a5363ce8ad4/README.md#L38-L57) |
| [paulfitz/daff](https://github.com/paulfitz/daff) | R06 · 可指定主键、忽略行顺序、按变化种类显示差异。 | 两期名单按工号比，不让一次重排淹没真正变化。 | [主键和变化类别](https://github.com/paulfitz/daff/blob/ad5a02efd58ea7a2a70bb888f65ab610d136db28/README.md#L63-L83) |
| [simonw/csv-diff](https://github.com/simonw/csv-diff) | R06 · CSV 载入将指定字段用作字典键。 | 反例。重复键会覆盖，先校验唯一性，再让用户比较。 | [按键构造映射](https://github.com/simonw/csv-diff/blob/26903b74eefcd65be761810f51b0e55c033bde66/csv_diff/__init__.py#L7-L26) |
| [xavctn/img2table](https://github.com/xavctn/img2table) | R01 · 表格和单格都能保留边界框。 | 从结果格回看来源小块，先用现有 OCR 框，避免再识别。 | [逐格坐标](https://github.com/xavctn/img2table/blob/fba48730e31debb85581f45d74c5a363b0f728a7/README.md#L366-L395) |
| [camelot-dev/camelot](https://github.com/camelot-dev/camelot) | R01 · 将表格网格、文字、轮廓等分别画出来协助纠错。 | 只在冲突处画边界。PDF 矢量线能力无法直接用于截图。 | [识别可视化](https://github.com/camelot-dev/camelot/blob/94885b1b5f0439454451145ae7aa33d7cbaf58a8/docs/user/advanced.rst#L144-L160)、[核对列线](https://github.com/camelot-dev/camelot/blob/94885b1b5f0439454451145ae7aa33d7cbaf58a8/docs/user/advanced.rst#L187-L199) |
| [jesseduffield/lazygit](https://github.com/jesseduffield/lazygit) | R06 · 先以差异块为单位，按需改成逐行选择。 | 先按新增、移除、变更汇总，再展开某一行的具体值。 | [选择粒度](https://github.com/jesseduffield/lazygit/blob/2edbc5edcdf0fe93cdb046454191a621ed71dcbb/README.md#L115-L117) |

### 阅读器、文献管理与文档解析

| 项目 | 可核对的机制 | 借鉴与取舍 | 直接证据 |
|---|---|---|---|
| [zotero/zotero](https://github.com/zotero/zotero) | R04 · 笔记中的标注能带着附件和位置回到原文。 | 让截图也能反查引用该版本的任务。反向查找属于本项目的延伸。 | [返回附件位置](https://github.com/zotero/zotero/blob/d2eb57063907a3dcbaba0f507463989e38339617/chrome/content/zotero/xpcom/editorInstance.js#L689-L705)、[标注和笔记](https://github.com/zotero/zotero-docs/blob/170d8449cf97062d9d05fe44f01342696f954c48/content/pdf_reader.md#L15-L21) |
| [logseq/logseq](https://github.com/logseq/logseq) | R04 · 在节点下将已链接和未链接的引用分开。 | 只显示明确保存的引用，不拿同名文件或相似文字猜关联。 | [已链接](https://github.com/logseq/logseq/blob/afc15c674e3b2f52ccd53c3014f44159f0d35a16/src/main/frontend/components/reference.cljs#L37-L46)、[未链接](https://github.com/logseq/logseq/blob/afc15c674e3b2f52ccd53c3014f44159f0d35a16/src/main/frontend/components/reference.cljs#L64-L75)、[节点引用](https://github.com/logseq/docs/blob/90ca0d224c44e57d75bba75d2cc83f4aef46dae5/db-version.md#L39-L46) |
| [hypothesis/client](https://github.com/hypothesis/client) | R07 · 用保存的精确引文核对位置匹配。 | 修改文字后不能把旧框冒充当前位置，明确降级到整块。 | [核对引文](https://github.com/hypothesis/client/blob/1c9d82c8beed244d42cb2f685ae17fdf4824ad70/src/annotator/anchoring/html.ts#L66-L95) |
| [obsidianmd/obsidian-clipper](https://github.com/obsidianmd/obsidian-clipper) | R07 · 可把高亮保存为离线 Markdown，模板决定收集的字段。 | 给出处编号一个可选格式，不自动收集来源网址。 | [离线摘录](https://github.com/obsidianmd/obsidian-clipper/blob/048e5ba7d392b580818da71da97f0eb82d1e9207/README.md#L1-L3)、[模板参数](https://github.com/obsidianmd/obsidian-help/blob/746bc2a1b2e9cb329038b9b2805ebc1ddf412bd7/en/Obsidian%20Web%20Clipper/Templates.md#L9-L13) |
| [koreader/koreader](https://github.com/koreader/koreader) | R07 · 按高亮样式排版，允许选择是否导出回链。 | 默认导出保持原样，只有明确开启才附页号。 | [回链选项](https://github.com/koreader/koreader/blob/e39e2b93b1ea8440422db4faacd3e312d2b89ff3/plugins/exporter.koplugin/target/markdown.lua#L40-L52)、[生成 Markdown](https://github.com/koreader/koreader/blob/e39e2b93b1ea8440422db4faacd3e312d2b89ff3/plugins/exporter.koplugin/target/markdown.lua#L108-L115) |
| [ocrmypdf/OCRmyPDF](https://github.com/ocrmypdf/OCRmyPDF) | R02 · 额外输出的文字文件可能略过原有文本页或跳过的页面。 | 导出或检索时说明实际文字覆盖，不能把缺失解释为无文字。 | [文本旁文件限制](https://github.com/ocrmypdf/OCRmyPDF/blob/be105958dda2e06e22ac6bafd12fac6092f3f676/docs/cookbook.md#L96-L110) |
| [cyanfish/naps2](https://github.com/cyanfish/naps2) | R07 · 扫描后可以组织页面，再生成文件。 | 继续沿用已有核页流程，新增重点是出处标记随重排保持稳定。 | [扫描和编排](https://github.com/cyanfish/naps2/blob/db7a65f452ac20fd2551ace720c45fe9e3f42f09/README.md#L9) |
| [tesseract-ocr/tesseract](https://github.com/tesseract-ocr/tesseract) | R01 · TSV 词条带框、尺寸与置信度。 | 现有通用行对象无分数，先用结构冲突，不伪造置信度百分比。 | [词框与分数](https://github.com/tesseract-ocr/tesseract/blob/a924623e6fde8a75bbbec4c642c9eea509b231e1/src/api/baseapi.cpp#L1488-L1500) |
| [datalab-to/marker](https://github.com/datalab-to/marker) | R07 · JSON 按块输出类型、位置多边形和子项。 | 导出时关联源图、原选区和结果块，拒绝让模型生成本地路径。 | [块与位置](https://github.com/datalab-to/marker/blob/7695e4c5827a796ce0debc10663ad2df0f409e3f/README.md#L338-L351) |
| [opendatalab/MinerU](https://github.com/opendatalab/MinerU) | R02 · 专门说明超长、超宽页面及跨页内容。 | 抽取极端长宽比做测试，不照搬大型推理管线或上游跑分。 | [版面覆盖](https://github.com/opendatalab/MinerU/blob/a59839375e15e946fe62fa9bf2e28b2e17b63f60/README.md#L57-L65) |
| [BurntSushi/ripgrep](https://github.com/BurntSushi/ripgrep) | R02 · 搜索可带匹配行上下文。 | 用户主动展开时显示局部命中，缩略图网格不常显私密文字。 | [上下文开关](https://github.com/BurntSushi/ripgrep/blob/496a9db8afade4e21334133af92fabff15f7cf4e/GUIDE.md#L1018-L1022) |

### 识码、单位换算与结构化文本

| 项目 | 可核对的机制 | 借鉴与取舍 | 直接证据 |
|---|---|---|---|
| [pat-selby/uniqr](https://github.com/pat-selby/uniqr) | R03 · 同时出现多个码时编号，可指向、点击或按数字选。 | 在原有结果窗内标号，不接管全屏，也不替用户补网址前缀。 | [多码交互](https://github.com/pat-selby/uniqr/blob/d4267264412c48010cb644cca65a92f70a86f610/README.md#L34-L47) |
| [WanzenBug/rqrr](https://github.com/WanzenBug/rqrr) | R03 · 先检出网格集合，再逐个解码。 | 项目已用此库。先验证回传多个位置的代价，无需引入第二个识码引擎。 | [多网格接口](https://github.com/WanzenBug/rqrr/blob/a9ca8ad3d7a0dac3684afbbdcaa53cbc092a1665/README.md#L16-L25) |
| [zxing/zxing](https://github.com/zxing/zxing) | R03 · 联系人、事件、无线网络、网址等分别解析，未知结果退回文字。 | 分类只为解释内容。敏感字段默认收起，禁止自动连接、导入或打开。 | [结果分类](https://github.com/zxing/zxing/blob/9ffe6068c4d625d43d137f3dbac864336a472a02/core/src/main/java/com/google/zxing/client/result/ResultParser.java#L41-L63)、[文字回退](https://github.com/zxing/zxing/blob/9ffe6068c4d625d43d137f3dbac864336a472a02/core/src/main/java/com/google/zxing/client/result/ResultParser.java#L86-L98) |
| [Flowdesktech/Snapboard](https://github.com/Flowdesktech/Snapboard) | R03 · 小码放大、反色重试，以及仅对网页链接给打开按钮。 | 这是去重对照。现有实现已有相似重试和链接限制，缺的是多码选择。 | [重试和结果](https://github.com/Flowdesktech/Snapboard/blob/379651086cd7ce6eb50733925ffe4c74f006fdab/README.md#L108-L112) |
| [sharkdp/numbat](https://github.com/sharkdp/numbat) | R05 · 以物理量类型区分长度、时间等维度。 | 缩小到几组明确单位，不接受任意程序或隐式跨维度计算。 | [量纲示例](https://github.com/sharkdp/numbat/blob/e8abf32b975fb03d5a554f5e7141cd50ae63e88d/README.md#L29-L43) |
| [kevinboone/uconv](https://github.com/kevinboone/uconv) | R05 · 容量换算同时支持公制和 IEC 单位。 | MB 与 MiB 分列展示，保留原单位。 | [不同单位制](https://github.com/kevinboone/uconv/blob/9eecb0bc98bd94ad2303aff559c7819ba22e06c1/README.md#L67-L71) |
| [Qalculate/libqalculate](https://github.com/Qalculate/libqalculate) | R05 · 可用高精度有理数、浮点和区间算术。 | 首版仅选定单位的十进制换算，显示舍入。暂不引入完整计算器。 | [精度和区间](https://github.com/Qalculate/libqalculate/blob/fb3ec7cd7e8e6affef11565abdfffc96c92edab6/README.md#L70-L76) |
| [BurntSushi/jiff](https://github.com/BurntSushi/jiff) | R05 · 在带时区的日历时间和时间戳之间转换。 | 日期和时长分开，秒与毫秒不清楚时要先选，暂缓自由文本跨时区解析。 | [带时区的算术](https://github.com/BurntSushi/jiff/blob/3655c2fe0a546984b8b6e64bc77db44e7ad25eaf/README.md#L30-L46) |
| [DevToys-app/DevToys](https://github.com/DevToys-app/DevToys) | R05 · 根据剪贴板内容推荐小工具。 | 改为仅在用户展开选文操作后判断，保留快捷操作的可预测顺序。 | [内容识别](https://github.com/DevToys-app/DevToys/blob/2dbbc8aa594978d11165a0e8112243c96a277dbc/README.md#L19-L23) |
| [PaulJuliusMartinez/jless](https://github.com/PaulJuliusMartinez/jless) | R11 · 把键、值、点路径、括号路径等设成不同操作。 | 从已打开的 JSON 只读预览取一项，保留原字符与转义信息。 | [复制对象与路径](https://github.com/PaulJuliusMartinez/jless/blob/e6cdef719c7319020391d6bbf838ab272ce44cf0/src/app.rs#L230-L241) |
| [jqlang/jq](https://github.com/jqlang/jq) | R11 · 从对象中只挑一个字段输出。 | 借用按字段提取的结果形式，不嵌入命令行解释器。 | [单字段示例](https://github.com/jqlang/jq/blob/77973ac49b72050b194716157c7854649ab546d1/README.md#L24-L33) |

### 用量、备份、问题反馈和帮助

| 项目 | 可核对的机制 | 借鉴与取舍 | 直接证据 |
|---|---|---|---|
| [ccusage/ccusage](https://github.com/ccusage/ccusage) | R08 · 分开已结束区间、活动区间和空档，投影基于时间戳估计。 | 对比两个清楚标注的时段，不套用其他产品的 5 小时窗口或账号配额。 | [区间定义](https://github.com/ccusage/ccusage/blob/f6c5a53d16ec9cee8dcc3d9403e7f93032dbda47/docs/guide/blocks-reports.md#L39-L54) |
| [junhoyeo/tokscale](https://github.com/junhoyeo/tokscale) | R08 · 区分全局价格与指定计价渠道，说明匹配顺序。 | 先显示使用哪一版单价。CLI 来源不能直接等同付费渠道。 | [计价依据](https://github.com/junhoyeo/tokscale/blob/6bd07fbe64160d8e41d8448c0c4fac69f144dd89/docs/provider-pricing.md#L3-L18) |
| [ActivityWatch/activitywatch](https://github.com/ActivityWatch/activitywatch) | R08 · 把窗口、浏览器和是否离开键鼠当作不同采集来源。 | 取其口径分离，不加入这些监听。命令行活动时长不能代表人的工时。 | [不同采集器](https://github.com/ActivityWatch/activitywatch/blob/90e40d004eb4435e461e6e0f0520bc2951d153ad/README.md#L98-L106) |
| [simonw/llm](https://github.com/simonw/llm) | R08 · 可将提示和响应存入 SQLite。 | 反向取舍。用量比较只需已有汇总，不存提示词或回答。 | [本地日志](https://github.com/simonw/llm/blob/57caccaf48cd7cac0db6b8c20d38d2d24bb1e077/README.md#L38-L44) |
| [restic/restic](https://github.com/restic/restic) | R09 · 恢复前可预演，说明将改写的对象，完整核验有读取成本。 | 沿用现有校验，再把覆盖、保留、跳过按模块排在一起。 | [恢复预演](https://github.com/restic/restic/blob/4ed79c0ab6c68dffb686b884f69b8ec9ade08b1e/doc/050_restore.rst#L168-L191) |
| [Byron/dua-cli](https://github.com/Byron/dua-cli) | R04 · 候选按组展示，刷新后撤销旧标记。 | 删除前重新核对，用户原来选的项发生变化时不能偷换成另一组。 | [分组与刷新](https://github.com/Byron/dua-cli/blob/7d6341390da970f56225d659dbfbe1be66598f10/README.md#L276-L281) |
| [qarmin/czkawka](https://github.com/qarmin/czkawka) | R04 · 把完全重复与外观相似的图片分开。 | 不要按视觉相似度替代任务原引用，也不要自动删掉带修订的截图。 | [相似与重复](https://github.com/qarmin/czkawka/blob/b56755077ff886e968db99aa3f5a89a1361529f9/README.md#L27-L34) |
| [docker/desktop-feedback](https://github.com/docker/desktop-feedback) | R10 · 问题模板分别收集现象、预期、操作步骤和版本。 | 复用诊断页构建信息，用户填三项即能得到一份本地问题单。 | [反馈字段](https://github.com/docker/desktop-feedback/blob/1a6b3abf77ae5ccb8b7f172bc049bd5557bea3ff/.github/ISSUE_TEMPLATE/bug.yml#L16-L31) |
| [ebanez8/openstep](https://github.com/ebanez8/openstep) | R10 · 支持插入手工步骤、调整次序、换图和裁剪。 | 从用户明确勾选的成品图开始，暂不加点击监听。 | [手工编辑](https://github.com/ebanez8/openstep/blob/8058980865ac07f261b97b7270776c486b942a16/README.md#L25-L32) |
| [Twest2/StepForge](https://github.com/Twest2/StepForge) | R10 · 可在编辑后补标题、箭头和模糊再导出。 | 沿用原截图重编工具，先解决错误截图可替换，不加一套独立编辑器。 | [修改步骤](https://github.com/Twest2/StepForge/blob/bbcf807c74f62c3df5fdb37b2d97df15a86a56cf/README.md#L117-L128) |
| [dvoSoftware/StepsRecorder](https://github.com/dvoSoftware/StepsRecorder) | R10 · 按阶段分组，裁剪时保留标注与内容的相对关系。 | 借用分段和明确输出范围，保留本地原件，只输出复核后的合成图。 | [步骤和图像](https://github.com/dvoSoftware/StepsRecorder/blob/0e18ee77a755ada574335e5fff1d9abb9863bb92/README.md#L67-L83) |
| [zkat/miette](https://github.com/zkat/miette) | R12 · 诊断可有稳定编号和附加帮助。 | 面向用户先说保留了什么、能怎么恢复，技术编号折叠。 | [诊断编号与帮助](https://github.com/zkat/miette/blob/e853bbf9bc78bbe0b225995de54a3108d77dcaf8/README.md#L108-L118) |
| [tldr-pages/tldr](https://github.com/tldr-pages/tldr) | R12 · 短说明以常见任务示例为主。 | 在具体失败处显示一条能立刻执行的本地示例。 | [例子优先](https://github.com/tldr-pages/tldr/blob/97f569babfdf4072dccb612d573a6c4ab7f2cb16/README.md#L47-L58) |
| [tstack/lnav](https://github.com/tstack/lnav) | R12 · 错误和警告建立索引，支持上一处、下一处。 | 让失败条目能逐条定位，不把运行日志正文做成常驻索引。 | [前后定位](https://github.com/tstack/lnav/blob/f323ad4a3a20af800dec7e84d3a27d627bb14c10/README.md#L15-L30) |
| [sharkdp/hyperfine](https://github.com/sharkdp/hyperfine) | R12 · 计时区分预热、冷暖缓存和异常值。 | 评估状态提示和重试体验时分开首次与再次操作，公开尾部耗时。 | [测量方法](https://github.com/sharkdp/hyperfine/blob/c5161524980522320c7d3425e714cc0965a869a5/README.md#L15-L20)、[缓存条件](https://github.com/sharkdp/hyperfine/blob/c5161524980522320c7d3425e714cc0965a869a5/README.md#L51-L59) |

## 四项优先建议

<a id="r01"></a>
### R01 表格导出前保留冲突格，点一下就能回到原图

**先修遗漏，再做核对 · M。** 识别清单时，用户看到空白，很难判断原件是否真的没有填。[隔离反例](evidence.md#grid)里，`B002` 已经识别出来，却在[推断合并区](../../apps/host/src/table.rs#L273-L319)时被排除。预览、复制、工作簿三个出口会一起受影响。继续把首格拉宽后，横纵同时误合并会让 6 个值只剩 3 个。隔离副本先核对其他格是否已有值，能通过本例的二维边界扫描。仅检查已有值还会漏掉在空白 B2 相交的两个合并区。隔离对照增加交叉检查后，两处候选都撤下并保留八个值。真实票据误拆率待验。

- **第一步**　在生成合并区前核对实际占用。如果非左上格已有独立内容，暂不合并，保留所有候选，标明“第 2 行编号和上一格重叠”。其余待合并区域仍要互查，共用坐标的候选先一起撤下。未解决时默认按分格保留文字，可返回原图核对。若两个识别框已被并到同一逻辑格，单独标注“同格两段”，不宣称能自动复原列。
- **第二步**　借 VisiData 的回选，在网格底部放“2 处待核对 · 下一处”。先处理冲突、用户指定唯一列中的重复或空值。按列查看重复属于自选检查，金额相同本来就可能合理。参照 img2table 保留本次框的坐标，按需显示小块，避免额外保留整张解码图。[当前 Cell 到 Table](../../apps/host/src/table.rs#L98-L122)没有把坐标传到最终结果，[通用识别行](../../apps/host/src/local_ocr.rs#L27-L32)也不提供跨引擎统一置信度。无法取回确认版本时只给行列位置。
- **验收**　三个基本输入及 12,600 个边界输入都不能静默丢值。真合并保留，选中 A2 不会偷带 A1，`001`、重号、`=1+2` 仍按原规则输出。取消、切源、再次识别时旧标记清空。记录原来组表和复核后各自耗时、额外内存与每百格误报数。若代价明显，先交付保值，按列统计后置。

<a id="r02"></a>
### R02 搜不到长图文字时，告诉用户覆盖范围并允许单张重识别

**先说明不完整，再试分带 · M，持久索引升级另算。** [合成检查](evidence.md#ocr)中，1080 × 14040 的图在历史识字路径只剩 157 × 2048，同一高度为 16 像素的字行约剩 2.33 像素。另一个边界是文字拼接超限后仍成功返回。图像质量和文字截断是两种情况。

- **入口**　[历史索引状态](../../apps/ui/src/home/shots/index.rs#L54-L74)旁增加“识别范围”。按实际来源区分“缩小识别”“文字有截断”“旧索引，覆盖未知”“识别失败”。普通完整索引无需多一个弹窗。搜索空结果只陈述“已检索的文字中未找到”。OCRmyPDF 的跳页说明值得借用。
- **复查**　[现有队列](../../apps/ui/src/home/shots/index.rs#L166-L234)只处理缺失或失败项。增加显式的“仔细识别这张”，可处理已成功与空结果。只读当前版本合成图，按行流式缩放，借[现有分带和接缝归属](../../apps/host/src/local_ocr/image.rs#L230-L280)。先把本次搜索命中和前后一句放在当前预览。用户未确认替换索引时不写回，重试失败也保留原索引。
- **兼容**　旧 `HTX1` 没有截断位。第一版只在当前会话明确显示已知结果。持久化需单独评估旧版读取、备份恢复、切目录、修订、旧文件清理，并让截断信息从产生处传出。搜索优化不能复用不完整结果排除更长查询。不要仅凭字符数反推。
- **验收**　按[六档高度](evidence.md#ocr)在顶部、接缝两侧和末尾放三个不同词，统计命中、重复、峰值内存和取消耗时。分带后仍不承诺找全。无同级像素预算下的稳定收益就保留覆盖提示，停下自动重建设想。取消、目录切换、文件变化后不得提交旧结果。

<a id="r03"></a>
### R03 一图多码时先选位置，再复制或打开

**可独立试做 · M。** 一张会议海报同时有报名和日程两个码。用户只想打开日程。[两个码互换位置](evidence.md#qr)后，现有结果随首个可解网格改变。底层 rqrr 已经给出多个网格，主要工作在坐标映射、去重和交互。

1. 复用[现有多尺度、正反色扫描](../../apps/host/src/surface/qr.rs#L13-L63)。在一次变换中枚举候选，坐标还原到用户框选的合成图。相同位置且内容相同才合并，两个位置恰好同文也保留两个编号。不同变换结果冲突要提示重框。
2. 单码保持现有结果。多码用[原结果窗](../../apps/ui/src/qr.rs#L58-L116)列出“左 1 · 网页”“右 2 · 文本”和可核对位置的小图，悬停或按数字切换，Enter 仅确认所选。选择前不覆盖剪贴板。沿用显式 HTTP(S) 链接校验，不补协议，不自动启动应用。网络配置、联系人等先折叠敏感字段，绝不据此连接设备或导入数据。
3. 首轮枚举完已有网格即可显示，再补同尺度反色。左右反色不同的样本里，成对扫描约 8 ms 检出两个位置，扫尽八次需 86–89 ms 且有重复。首轮无结果保留原回退，否则「继续查找」才试额外增强和放大。已经选中的编号不随迟到结果漂移。先按最多 9 个可选位置和可取消扫描做试验，更多时明确提示缩小范围。测单码首个结果时间及最坏额外扫描时间。只完成一个尺度时不要写“共找到全部”。

**验收**　单码、AB、BA、同值异位、旋转、小码与反色混排、遮挡、非网址、取消。编号与指向位置一致，切换不打开链接，代码内容不写日志。只选右侧时复制出的确为右侧原值。未新增全局键和常驻任务。

<a id="r04"></a>
### R04 在截图上查看关联待办，删除前说明会影响谁

**跨模块优先 · M。** [截图和录屏标记转入](../../apps/host/src/todo/ingress.rs#L35-L67)已有来源引用，任务可[打开旧版本](../../apps/host/src/surface/gallery.rs#L165-L179)。反向操作仍有空白。[手工清理](../../apps/ui/src/home/shots/capacity.rs#L116-L167)会核对记录和版本，[最终提示](../../apps/ui/src/home/shots/capacity.rs#L289-L323)列出将删的内容。今天可以在这里多回答“哪些任务会失去来源”。

- 对截图历史中的一条记录点“相关待办”，按需向持有任务库的组件请求匹配。只核对显式保存的 `kind + target` 和确切版本，按未完成、完成、回收站分开计数。先只显示数量，展开才看标题。无关联时不常驻空徽标，不保留第二份任务索引。
- 手动删除单张、多选、清空或空间管理前，核对**所有将删除的版本**，展示“2 项未完成待办将无法查看原图”。默认可取消或排除被引用的整条记录，排除后重新计算可释放量，不自动补选下一张。允许明确继续，待办仍保留，提示旧引用已失效。自动按条数淘汰和版本上限先保持原义，明确这项提示不会永久保护来源。
- **验收**　A1 被任务甲引用，A2 是新修订，删除 A 整条必须命中甲。A 的同名副本不能命中。任务清单或截图版本在确认期间有变时重算。未保存引用、待办库锁定、引用失效须分别显示，查询失败不能显示“0 项”。先验证单图与人工删除，再决定是否扩到带时间偏移的录屏标记。

## 四项能省去切换应用的操作

<a id="r05"></a>
### R05 划到带单位的数字，直接复制换算结果

**先试固定单位 · S。** 看到“上传上限 5 MiB”，需要判断“5.1 MB 能放下吗”。在划词的更多操作里显示“5 MiB = 5.24288 MB = 5,242,880 字节”。点结果复制，原文不动。也可在单条剪贴板文字详情中复用。

- [划词动作](../../tools/paste-lab/src/bin/selection-toolbar.rs#L345-L406)已有本地复制及需要交给宿主的其他操作。参考 Numbat、uconv 和 DevToys，识别只发生在用户展开更多之后。先支持一段完整数字与 B、KB、KiB、MB、MiB、GB、GiB，ms、s、min、h，mm、cm、m、km。优先选其中两组验证。按钮不挤动原有高频项。
- 限制长度、精度和溢出，用明确十进制比例，舍入加“约”。严格区分 b 和 B。`5m`、`1,234`、日期、版本、多个量混写或不清楚的缩写不给确定结论。带时区的时间戳另行设计，必须先明确单位与时区。不做汇率、不执行表达式、不读额外剪贴板内容。
- **验收**　`2 GiB` 显示 2048 MiB，`1.5 h` 显示 90 min。`5 Mb` 不能静默当作 5 MB。前导零编号、网址、混合日志不应触发。复制仍需明确点击并遵守原有私密写入策略。若新增宿主协议或不能复用动作入口，提升到 M，先收在单条详情里。

<a id="r06"></a>
### R06 两张表按编号对账，区分换行序和改内容

**先用固定样本验证 · L。** 现有[双图比较](../../apps/ui/src/home/shots/compare.rs#L58-L111)和[表格识别](../../apps/host/src/table.rs#L33-L81)各自可用。对账有不同问题。两期名单调了顺序，究竟谁新增，谁被移除，哪一个数从 8 改到了 9？

| 示例 | 表 A | 表 B | 目标结果 |
|---|---|---|---|
| 工号 / 件数 | 001 / 5，002 / 8，003 / 4 | 002 / 9，004 / 3，001 / 5 | 002 改数，003 移除，004 新增，001 只换位置 |

1. 只在已有双图比较里提供“分别框表格”，不自动 OCR 两张整图。可先原型化为两个已审核的 TSV 选区。用户核对表头和键列。上表以字符串工号为键，`001` 与 `1` 始终不同。
2. 借 daff 的指定键比较，先按字符串精确匹配。空键、重号、跨行合并、未核对的 R01 冲突和列名对不上时显示“无法配对”，不要擅自只取最后一行。首版只处理相同列结构和单一键列。结果分新增、移除、值变更、待核对，调序单列提示，可点开两边原格。
3. **验收**　行随机重排十次不能改变内容结果。含两个 `002`、重复表头、`1O` 与 `10` 时不得静默配对。各组计数与两边行数可逐项核销。只允许按已核对范围复制差异，原表不改，不提供自动合并。若自己核对键和列已经比直接查看慢，保留 R01 和 [T03](text.md#t03) 即可。

<a id="r07"></a>
### R07 文档导出时给引文带上源图和选区号

**文档摘录 · M。** [现有文档](../tools-guide.txt#L244-L252)可追加多张、重排选区、编辑识别结果。[Markdown 生成](../../apps/ui/src/document/export.rs#L113-L160)保留标题、段落、公式和插图，纯文字段落没有稳定的出处注。整理培训材料时，一旦拖动段落就难回到“第二张截图右下角那条说明”。

- 增加“附出处编号”选项，默认关闭。开启后在段落组末尾附“源图 02 · 选区 03 · 已校对”，文末附来源对照清单。编号首次确认选区时分配，重排不变。来源仅为本次会话中可理解的短编号，导出文字不含绝对路径、窗口名、网址、隐含缩略图或可执行链接。
- KOReader 的可选回链、Zotero 的原文定位和 Hypothesis 的引文核对适合分层使用。会话内可以返回原图。文字已改时回到选区，不能用旧字框定位。导出文件只承诺编号能对应清单。若需要配图，再明确勾选合成后的区域并逐张复核。取消时不残留额外素材。
- **验收**　A 图两块、B 图一块，按 B1、A2、A1 输出，再删 A2，B1 不变成 A1。金额、代码围栏、行内公式和插图路径不能被出处标记打断。关闭选项时对照现有样例逐字一致。用户编辑过的文字不能伪称逐字引用。

<a id="r08"></a>
### R08 用量页回答“这周比上周多在哪里”

**只读对照 · M。** [现在](../tools-guide.txt#L73-L84)已有多来源、模型与项目筛选，日时月趋势、价格版本和部分计价。[最近 7 天与 30 天](../../apps/host/src/usage/query.rs#L322-L359)是滚动汇总。建议增加**相同筛选、等长两个时段**的直接比较，让人区分输出增多、缓存构成变化和价格变化。

- 「趋势 → 与前一段比较」。选 12 月 14–20 日时，对照 7–13 日。默认使用完整本地自然日，今天尚未结束就标“进行中”，不把半天与整天混算。展示各来源、模型或项目对净变化贡献最大的三项，可展开全部。只读取已有账本和明细，不扫描新日志，不读取原文，不开启统计。
- [查询按项目切到明细](../../apps/host/src/usage/query.rs#L234-L270)。任何一侧明细不完整或缺历史时注明范围，不能把未知当成 0。缓存开关同时影响两边 Token 口径。费用沿用[按日单价](../../apps/host/src/usage/pricing.rs#L118-L146)，价格变更时标明生效日。任一侧部分计价时，给各自已计价部分和缺价模型，隐藏不可比的总费用涨跌。
- **验收**　基期 100，本期 140，项目 A 增 60、B 减 20，净增 40。基期可确认是 0 时显示“新增 140”，不除以零。上周缺一整天、跨月调价、项目筛选、切换缓存读取及取消旧查询均有单独用例。没有足够覆盖信息时标“仅比较已记录用量”。不能据此表示账户真实剩余额度或预测重置时间。

## 四项适合按需加入的维护与开发工具

<a id="r09"></a>
### R09 恢复备份前并排看本机和备份，说明哪一份会被替换

**恢复安全 · M。** [现有预览卡](../../apps/ui/src/home/system/backups.rs#L177-L258)有模块数量、大小、待办摘要、空模块保留和外部历史提醒。[恢复函数](../../apps/host/src/settings/data/backup.rs#L566-L608)也会再校验清单和目标。restic 的恢复预演还能回答“我的当前内容有哪些会失去当前入口”。

- 在现有预览里按模块显示「本机 → 备份 → 恢复后」。例子为“待办 38 项 → 31 项 → 用备份的 31 项替换”“截图 → 备份无内容 → 保留”。总数少七项不能推断具体丢了哪七项。两边计数口径不同则注明“文件数”或“任务数”，不能横向减。
- 只在预览后且用户展开对照时，向模块请求同口径聚合，不读凭据、不列原文。当前库被占用时标“未能核对”，不能填零。确认时重新核验当前代次和备份身份，任一方变化都重看。成本过高可先做待办一个模块。
- **验收**　旧备份无待办、待办为空、待办非空、统计关闭、只恢复设置、外部截图目录及原版 ZIP 只导入图片分别测试。不能把整体替换说成合并。相同总数仍可能是完全不同的内容。没有确认时不写数据、不重启。

<a id="r10"></a>
### R10 用已选截图生成一份可先看后保存的问题单

**本地交付 · M。** 现在用户可以[导出本机诊断摘要](../../apps/host/src/settings/diagnostics.rs#L140-L215)，也可以[从录屏标记导出图文步骤](../../apps/host/src/recording/projects/steps.rs#L51-L86)。用户实际反馈经常需要另外核对构建号。Docker 的反馈模板和 OpenSteps 的手工步骤提供了一个更短的入口。

1. 从截图历史选 1–6 张，点“整理为问题单”。填预期、实际、操作步骤三项。已有编号说明图 [V02](visual.md#v02) 可直接作附件。可插空白步骤、重排图片或删图，不自动记录鼠标和窗口。
2. “附本机版本”单独勾选并预览。**当前运行构建不一定是截图当时的版本。** 分开显示“收集时构建”“复现时构建，未填则未知”。需要时另选系统版本和缩放，默认不附诊断 ZIP、日志、路径、旧修订、识字文本或模型配置。
3. 输出一份 Markdown 和编号合成 PNG。借用现有录屏步骤里对说明文字的转义，手写路径无效。遮挡检查只针对将输出的版本，用户确认后重新编码合成像素，原图和旧版不进附件。不发 GitHub、不连第三方平台。

**验收**　选图后修改版本必须重新确认。删去中间一张，输出中不留其图片或索引。用测试标记分别放入标题、截图旧版、说明和日志，检查输出只含用户确认的字段及最终可见像素。磁盘不足时说明已写内容，不能覆盖已有同名目录。

<a id="r11"></a>
### R11 在只读预览中复制 JSON 的一个值或路径

**开发者按需 · M，先处理 D06。** [本地搜索](../../apps/host/src/local_search.rs#L1386-L1404)已有 JSON 排版，[预览框](../../apps/ui/src/local_search/preview/view.rs#L510-L527)以文字展示。需要从配置示例取一个值时，可以借 jless 的区分方式。

- 优先修复 [D06](desktop.md#d06) 的原文保真。只有完整、可靠解码、深度和节点数在预算内的结果提供“复制原值”“复制字段路径”。原值使用原串的确切范围，保留字符串引号及转义。路径用清楚的括号写法，例如 `["a.b"][0]["name"]`，按钮不执行代码。缺失、重复键或替换字符导致歧义时保留原文选择，说明不能确定唯一路径。
- 仅用户点击才产生写入，默认不展开长字段。已有文件只读、预览体积限制和私密复制约束继续生效。若无法维持这些边界，保留文字选择即可。
- **验收**　点号、空键、转义引号、中文、空数组、重名键、超长整数和截断文件均覆盖。路径与值不能混淆。换文件、改名、窗口失焦时旧操作失效，不建立文件内容索引。

<a id="r12"></a>
### R12 批量任务结束后只看失败项，并能逐项回到现场

**从截图历史识别开始 · M。** [现有队列](../../apps/ui/src/home/shots/index.rs#L166-L255)显示待处理数量、条目状态和错误；“识别未索引项”会把从未尝试的也纳入。[PDF 失败](../../apps/ui/src/home/shots/pdf.rs#L202-L238)已经会留下未完成页。借 lnav 的错误跳转和 miette 的原因提示，先补**本批**失败集合及下一步动作。

- 用户手动启动一批后，结束时显示“已写 15 · 无文字 2 · 失败 2 · 取消 1”。点击“查看失败”只定位这两项。信息按结果说明、可重试动作、可选错误号展开。“原图已变化”引导重新选择，“已关闭本机识字”定位设置，“超限”建议缩小选区。不要一律重试。
- 只在当前页面保留本批 ID、版本、状态和有限原因枚举，不存正文和绝对路径。取消的不算失败，用户未授权的其他图片不能加入重试。已完成、切库、关闭页面后释放。不要为了统一入口做跨进程常驻任务中心。
- **验收**　用 20 张合成记录复核上述分布。新加入第 21 张、替换一条失败记录后，重试只处理仍匹配的那条。连续按重试不会重复提交。区分首次加载与已预热，比较到首个可操作结果的时间、取消后额外完成数及后台存活时长，未测前不承诺变快。

## 组合和取舍

先试 R01、R02 提示、R03、R04 的单张路径。R06 依赖表格保值，R11 依赖 JSON 原文可靠。R10 和 V02 共用图片核对，保留两个不同结果。R02 和 R12 复用队列，前者说清一次识别覆盖了多少，后者告诉用户一批里哪些要重试。

暂缓把 OCR 文字无提示塞入 PDF 隐藏层。现有 PDF 写入[合成 RGB 页面](../../apps/host/src/surface/export/pdf.rs#L24-L82)，历史索引只存文字。可搜索 PDF 还要有最终页对应的位置、字体、顺序、遮挡复核和逐页可检索性说明。先用 V01 解决可读性。也暂缓全盘扫描找相似图、常开活动追踪、引入完整脚本执行和下载大型识别模型。它们的常驻代价、隐私边界或维护量超过本轮目标。
