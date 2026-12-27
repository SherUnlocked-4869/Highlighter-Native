# 看懂跨时区会期，从一串通知里取出编号

2026-12-27 · Highlighter Native `6a56739` · 8 个 GitHub 项目 · 两项离线工具建议，未开发、未实测 · [总览](README.md)

**先试 [U03](#u03)。** 收到跨年直播通知，最想知道的是自己这边要在哪天几点打开。另一类重复劳动出现在领票、报销和排查日志时，[U04](#u04) 可以从几段文字中拿出同一类编号。

## 项目样本

| 项目 | 可核对的机制 | 借鉴与取舍 | 直接证据 |
|---|---|---|---|
| [silverbucket/timezone-translate](https://github.com/silverbucket/timezone-translate) | U03 · 选中网页时间再触发换算，对话框分列来源与目标时区，点选才复制。 | 保留原文和本地结果并排。来源不明时不猜缩写。 | [选中到复制](https://github.com/silverbucket/timezone-translate/blob/962569aaa30ce690fa10dae0ec7b9258db2d953a/README.md#L47-L53) |
| [BurntSushi/bttf](https://github.com/BurntSushi/bttf) | U03 · 给日志中的时间打标、换成本地时间，再嵌回原行。 | 借同一时刻换种写法的用法。只预览一处，不扫描日志文件或改写原行。 | [时间转换示例](https://github.com/BurntSushi/bttf/blob/8e68c6f0989f0874c714a3b602be86565f4430e0/README.md#L98-L109) |
| [chronotope/chrono-tz](https://github.com/chronotope/chrono-tz) | U03 · 演示伦敦与纽约的时差随日期变化，夏令时切换时加 24 小时可能改变当地钟点。 | 用事件当日的本地偏移，结果带日期。跨地会期与日历间隔分开处理。 | [跨日换算](https://github.com/chronotope/chrono-tz/blob/64c3e4daa9fa5a4ee4d5a6098609790142552fe5/README.md#L55-L65)、[时钟切换](https://github.com/chronotope/chrono-tz/blob/64c3e4daa9fa5a4ee4d5a6098609790142552fe5/README.md#L86-L95) |
| [yoshihitoh/ut-cli](https://github.com/yoshihitoh/ut-cli) | U03 · 显式指定毫秒精度，输出保留小数与偏移。 | 纯数字须主动选择 Unix 秒或毫秒，不按长度认定为时间。 | [单位与输出](https://github.com/yoshihitoh/ut-cli/blob/5552d50f058766cbbf433c594b0ca0b09142883d/README.md#L180-L189) |
| [dantheuber/clipless](https://github.com/dantheuber/clipless) | U04 · 编号等匹配结果逐个可选，支持按规则找出工单号。 | 只在用户选区内按需提取，不持续检测每次复制。 | [逐个点选](https://github.com/dantheuber/clipless/blob/6c669bc0551f4bb5ac4a08cdeb9acd2be893d8db/README.md#L48-L56) |
| [rcoh/angle-grinder](https://github.com/rcoh/angle-grinder) | U04 · 解析日志时可保留不匹配的行，也可禁用自动类型转换。 | 显示未匹配行数，保留前导零。无需用户写匹配表达式。 | [保留行与原值](https://github.com/rcoh/angle-grinder/blob/9c2fc8846d7e950160579ef0b2d7ca56a76688e9/README.md#L202-L204) |
| [google/textfsm](https://github.com/google/textfsm) | U04 · 可规定字段不能为空，也可让某列继承上一行。 | 空编号要告知用户，不能拿上一条补齐。 | [必填与沿用](https://github.com/google/textfsm/blob/d8f678058e4b694cdad68e1acf37d83296278699/textfsm/parser.py#L126-L134)、[舍弃记录的分支](https://github.com/google/textfsm/blob/d8f678058e4b694cdad68e1acf37d83296278699/textfsm/parser.py#L653-L661) |
| [r1chardj0n3s/parse](https://github.com/r1chardj0n3s/parse) | U04 · 解析结果携带各字段在输入里的起止位置。 | 用选区内的位置回看原行，重复值仍能分别定位。 | [匹配范围](https://github.com/r1chardj0n3s/parse/blob/f2cddeb909f09fae7b9c5680339fee648a87b2ef/README.rst#L310-L319) |

## 共用入口和读取范围

先放在剪贴板的[文字详情标题栏](../../apps/ui/src/clipboard/sheet.rs#L346-L387)，只在用户选中文字后提供「选段工具」。没有开历史时也可[从划词临时收录](../tools-guide.txt#L378-L381)。首版不扩展划词进程协议，不调用模型、扫描其他记录或另存结果。

- 普通文本详情可能只显示[命中位置附近的 64 KiB](../../apps/ui/src/clipboard/sheet.rs#L14-L45)。只取已加载、拖选结束的 `Sheet::range` 非空切片。[task_text](../../apps/ui/src/clipboard/sheet.rs#L107-L125) 在完整详情无选区时可退回全文，这两项不能照搬。位置以显示文本为准，不能把换行转换后的字节位置用于定位。
- 预览不写剪贴板。点「复制结果」时重新核对[记录、来源与操作状态](../../apps/ui/src/clipboard/task_transfer.rs#L104-L137)，并核对选区、选项及剪贴板是否变化。沿用[发布前后的检查](../../apps/ui/src/clipboard.rs#L1239-L1287)，新增明确的结果内容分支，防止退回复制整条。保留 Shift 跳过历史选项，不自动粘贴。选区改变或关窗即清除结果。

<a id="u03"></a>

### U03 这场直播在我这里是星期几、几点

**入口与成本 · M**　选中通知里的一处完整时间 →「换成本地时间」。并排显示原文、本地日期、星期、钟点和该时刻的 UTC 偏移。若本地日期不同，标明相差的日历天数。只有单击结果才复制带日期与偏移的本地时间。

**真实缺口**　[待办时间](../../apps/host/src/todo/clock.rs#L1-L16)按本地日历分钟记录。[用量日志解析](../../apps/host/src/usage/codex.rs#L129-L142)在省略偏移时按 UTC 处理，[数字时间戳](../../apps/host/src/usage/codex.rs#L201-L215)按量级推断单位。[local_parts](../../apps/host/src/usage/time.rs#L149-L161)在系统转换失败时会退回 UTC。会议时间应单独返回成功或失败，沿用日期校验，不能把兜底值显示成当地时间。

**首版边界**　只接受年月日、时分及明确的 `UTC`、`Z` 或 `±HH:MM`，可带秒和最多三位毫秒。纯数字必须另选「Unix 秒」或「Unix 毫秒」。拒绝 `CST`、缺日期、无偏移、越界或多时刻混写。不得用今天的偏移替代事件当日规则。暂缓城市搜索、日期差和建提醒。

**样例与放弃条件**　将目标固定为 UTC+08:00，`2026-12-31 18:30 UTC` 与 `2026-12-31T23:30:00+05:00` 都应得到 `2027-01-01 周五 02:30 +08:00`。手选毫秒后，`1798741800123` 应显示到 `02:30:00.123`。另测时钟回拨时的两个同名钟点，结果须带各自偏移。若系统规则无法确认，停在原文并说明原因。若必须靠猜测日期或单位才能覆盖常见通知，暂缓自动识别。

<a id="u04"></a>

### U04 选几段通知，按同一标签列出报名号或工单号

**入口与成本 · M**　选中多行 →「提取编号」→ 选择「报名号」「订单号」「工单号」或 `request_id`。在原详情里列出值和选区内的行号，点行号回看出处。勾选后按原顺序复制，一行一个。已有[选段复制](../../apps/ui/src/clipboard/sheet.rs#L635-L645)只能取连续内容，[合并](../tools-guide.txt#L369-L371)面向多条记录，均需手动剔除同一段中的其他信息。

**首版边界**　只认完整标签后跟中文冒号、英文冒号或等号。值限 ASCII 字母或数字开头，后续只接受 ASCII 字母、数字、短横线和下划线。逐行检查分隔符，缺值、同一行同名多值、边界被选区截断都单列待核对。选区首尾若碰到标签或值，只在能从选区内分隔符或已知原文起止确定边界时采用，不为判断边界向外多读。保留重复和前导零，不跨行补值。建议最多 500 行，超出时要求缩小选区。无需开放正则、识别账号凭据、打开网址或修改原条目。

**样例与放弃条件**　下面五行选「报名号」，应有三行命中、一行缺值、一行无此标签。第 1 行和第 4 行能分别回看，取消勾选第 4 行后只复制 `0007` 和 `A-19` 两行。粘到表格软件时仍应提示其可能重解释数字。

```text
东场 报名号：0007，入口 A
西场 报名号：A-19，入口 B
补录 报名号：
东场 报名号：0007，已确认
工单号=0032
```

再试 `旧报名号：88`、`报名号：A/19`、`报名号：=1+1` 与仅圈到编号前半段。不得截取后半个标签、复制残值或把表达式混入结果。若不能标明缺失与歧义、不能只写入勾选内容，保留普通选段复制。
