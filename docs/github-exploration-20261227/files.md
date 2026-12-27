# 本地搜索里核对两份文件

2026-12-27 · [总览](README.md) · 基线 `6a56739` · 8 个固定提交样本

**先做 U01。** 下载目录和项目目录各有一份「合同.pdf」，发给同事前最想确认的是内容有没有变。若要两份都发，再用 U02 看放到同一目录会不会撞名。现有[结果行](../../apps/ui/src/local_search/rows.rs#L340-L368)能定位、复制文件和路径，[预览](../../apps/host/src/local_search.rs#L1421-L1465)限制读取量，不能据此前缀判断整份内容。两个入口都放在当前文件的「更多」里，不占全局快捷键。

下表按 GitHub 固定版本核对。后文是设计与待验收样例，未运行产品、上游工具或读取真实文件做比对。

| 项目 | 可核对的机制 | 借鉴与取舍 | 直接证据 |
|---|---|---|---|
| [adrianlopezroche/fdupes](https://github.com/adrianlopezroche/fdupes) | U01 · 重复文件工具重回两端开头，逐块比长度和内容，发现差异就停。 | 只读用户点选的两份。要单独处理读错，两端都读到零字节未必已正常结束。 | [confirmmatch](https://github.com/adrianlopezroche/fdupes/blob/942e5708bcbb443542b81edd72e8ba2a017ad469/confirmmatch.c#L31-L56) |
| [python/cpython](https://github.com/python/cpython) | U01 · 文件比较默认允许类型、大小、修改时间相同就返回相同，还会缓存旧结果。 | 这条捷径适合快速筛选，不能回答两份合同是否逐字节相同。 | [浅比较与缓存](https://github.com/python/cpython/blob/70b1dbcd5e5b1abc824a466d3f9e05daab3dfefc/Lib/filecmp.py#L53-L84) |
| [openjdk/jdk](https://github.com/openjdk/jdk) | U01 · Java 的 Files.mismatch 累计已读长度，加上块内首个差异位置。若一份只是另一份的前缀，位置是短文件长度。 | 借用差异定位。首版长度不同立即报告大小差，不声称已找到首个差异。 | [返回值](https://github.com/openjdk/jdk/blob/24748851fd782c7146cc2cd48307582377261617/src/java.base/share/classes/java/nio/file/Files.java#L1437-L1451)、[分块比较](https://github.com/openjdk/jdk/blob/24748851fd782c7146cc2cd48307582377261617/src/java.base/share/classes/java/nio/file/Files.java#L1468-L1492) |
| [BurntSushi/same-file](https://github.com/BurntSushi/same-file) | U01 · 同一文件可能有两个路径，Windows 实现说明了同时保持两个句柄及不同文件系统的标识宽度问题。 | 硬链接要提醒，避免把两个路径误当成独立备份。 | [句柄和标识局限](https://github.com/BurntSushi/same-file/blob/01cad2988f17b0c0e133355f80cc62ebdf59c5c8/src/win.rs#L9-L21)、[比较字段](https://github.com/BurntSushi/same-file/blob/01cad2988f17b0c0e133355f80cc62ebdf59c5c8/src/win.rs#L135-L147) |
| [ayoisaiah/f2](https://github.com/ayoisaiah/f2) | U02 · 改名工具区分「目标已有同名项」和「本批两项指向同名」。 | 只核对本批。目标目录不打开，不能宣称复制时不会覆盖。 | [冲突分类](https://github.com/ayoisaiah/f2/blob/787d2e7705faee86617944f82ba7d384c7f0e27a/docs/guide/conflict-detection.md#L20-L33) |
| [beetbox/beets](https://github.com/beetbox/beets) | U02 · 音乐库整理时单列路径分隔符，另处理末尾句点、空白和跨平台命名。 | 试填文件名时指出分隔符位置，不能把歌曲名里的斜杠解释成新目录。 | [字符替换](https://github.com/beetbox/beets/blob/c7422d1933b294f9d39ebd19ed47cc201473be1d/docs/reference/config.rst#L170-L179)、[路径分隔符](https://github.com/beetbox/beets/blob/c7422d1933b294f9d39ebd19ed47cc201473be1d/docs/reference/config.rst#L189-L200) |
| [thombashi/pathvalidate](https://github.com/thombashi/pathvalidate) | U02 · 文件名校验按平台选词表，Windows 表含上标数字和零号设备名。 | 区分微软列出的限制与工具自行加严的规则。 | [平台词表](https://github.com/thombashi/pathvalidate/blob/1ca0a50fce51d5b5bd633457a72abf74dbe3112d/pathvalidate/_filename.py#L126-L157) |
| [parshap/node-sanitize-filename](https://github.com/parshap/node-sanitize-filename) | U02 · 清洗后的名称可能为空，两个不同输入也可能得到同一名称。 | 保留用户原文，提示冲突，让用户自行试改。 | [空名和重名反例](https://github.com/parshap/node-sanitize-filename/blob/2b8eeff90193308fa88450f039fbc7ab388a88e0/README.md#L51-L72) |

<a id="u01"></a>

### U01 核对两份同名文件的内容

**M · 可独立上线。** 选 A →「设为参照」→ 换词搜索并选 B →「与参照比较」。面板同时显示两边文件名、所在目录、实际大小。保留普通 Enter 和 Space。仅点比较才读正文，按 Esc 取消，关闭面板就清掉参照。结果限定为「同一文件的两个路径」「主数据流逐字节相同」「内容不同」或「未完成」。大小不同就列出两个数。等长但内容不同，显示从 1 开始的首个不同字节位置，不展示附近内容。相同只针对这次读取的内容，不含附加数据流、权限、时间等信息。

**先确认读的是哪份。** [SearchItem](../../apps/host/src/local_search.rs#L216-L227)只有路径和摘要等字段，[刷新](../../apps/ui/src/local_search/query.rs#L229-L246)按路径找回选择，文件可能已被同名替换。选 A 时在后台记录当时的文件身份和大小，随即释放句柄。比较时重新核对 A，打开当前 B，持有两端只读句柄。参考 [Identity::read](../../apps/host/src/file_identity.rs#L43-L74) 在读前后校验卷、编号、大小与变更时间。只对可可靠区分身份的本地普通文件给结论，优先限 NTFS。判断是否同一文件按[同时打开的两个句柄](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_id_info)核对。相同路径重复选择时提示换一份，换版、读取失败或身份不明均停止。

**控制开销。** 借用[待办本地文件的逐层检查](../../apps/host/src/todo/ingress/file.rs#L28-L67)。排除网络盘、重解析点、[离线或可能触发下载的占位项](https://learn.microsoft.com/en-us/windows/win32/fileio/file-attribute-constants)，无法在打开正文前确认本地可用就跳过。[搜索结果解码](../../apps/host/src/local_search.rs#L629-L638)允许有损转换，新动作需保留解码是否完整的信息，不能拿替换后的路径试开。沿用[预览任务的取消思路](../../apps/ui/src/local_search/preview.rs#L42-L73)，每次一对，建议先限每份 256 MiB。每侧 64 KiB 缓冲，短读补齐，逐块检查取消，核对总长度和正常结束。换行规范化或文字解码都会掩盖差异，比较中都不做。换选、刷新或隐藏后丢弃过期结论。无自动去重、删除、联网或持久记录。

**验收和放弃条件。** 两份文件的前 524,288 字节均为 ASCII 字母 a，最后分别追加 b 和 c，强制相同修改时间。应报第 524,289 字节不同。再测两个空文件、硬链接、文件名相同但中途替换、分块短读、两端同一位置报错和取消。等长文件不能凭摘要判相同。若无法避免唤醒云文件、长时间占用其他程序正在编辑的文件，或无法让过期结果失效，暂缓该动作，只显示两边元数据。

<a id="u02"></a>

### U02 放进同一目录会撞名吗

**S · 先检查两份名称，接入 [D03 暂存组](desktop.md#d03)后扩为 M。** 选中文件点「检查名称」。默认核对当前名，有参照时并列显示两份。可在原名旁试填交付名，或输入假想的目标目录，冲突行互相定位。不同目录下的同名文件恰恰值得提示。[现有合并查询](../../apps/host/src/local_search.rs#L366-L380)按完整路径去重，解决不了这个问题。检查本身只计算字符串，不访问目标、不打开文件、不写剪贴板、不改名，也不影响原来的复制或拖出。清楚标注「试填仅供核对，复制仍用原名」。

**三类提示。** 先报同组完全重名，再用 [Windows 序数忽略大小写比较](https://learn.microsoft.com/en-us/windows/win32/api/stringapiset/nf-stringapiset-comparestringordinal)提示潜在碰撞。按[微软命名说明](https://learn.microsoft.com/en-us/windows/win32/fileio/naming-a-file)指出空名、禁用字符、末尾空格或句点、含扩展名的保留设备名。仓库[待办导入的文件名检查](../../apps/host/src/todo/ingress/file.rs#L4-L35)还会拒绝 `COM0` 等名称，应单列为本应用的兼容性提醒。最后，仅对填入普通绝对目录的情形，按拼接后的 UTF-16 单元数加结尾空字符评估[传统 260 限制](https://learn.microsoft.com/en-us/windows/win32/fileio/maximum-file-path-limitation)。超过只提示部分程序可能不支持。无告警也要写「未检查目标已有文件」。

**验收和放弃条件。** 纯字符串输入 `A\Report.pdf` 和 `B\report.pdf`，应提示潜在重名。把后者试改为 `Report.pdf` 时标完全重名，改成 `报告（二）.pdf` 时消除该提示。再试 `NUL.tar.gz`、`COM¹.txt`、`.env`、尾随空格和含表情的 259、260 单元完整路径，长度均不计结尾空字符。前两项报保留名，点开头本身不报错，最后一组只有 260 触发长度提醒。若试用者误以为试填会自动改名或目标已检查，取消试填，保留同组重名提示。
