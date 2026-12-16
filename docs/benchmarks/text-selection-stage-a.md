# A-02 跨段文本选择复测 · 2026-12-16

## 实现和边界

正文使用 GPUI 0.3.0 的 StyledText 和 TextLayout。绘制阶段只收集实际进入画面的布局，点击时按换行后的行高和字形定位，再将 UTF-8 字节偏移对齐到 Unicode 字素边界。按消息在筛选结果中的位置及段内偏移排序，正反向选取共用范围。当前帧只为可见正文着色，复制时才读取中间的消息内容，段内软换行不写入字符串，显式换行输出 CRLF，消息之间额外空一行。

拖选只包含消息正文。点选与 Shift 连选整行仍包含标题，搜索变化时清除选区。Ctrl+C 仅在列表聚焦且选区有效时提交，测试读取同一文本构造函数的返回值，未写桌面剪贴板。实鼠拖选、跨窗口、拖出视口自动滚动、读屏选区通报和系统剪贴板回读未验收。

## 复测

```powershell
cargo build --release --locked -p highlighter-native --features input-probe
.\target\release\highlighter-native.exe --secondary --selection-probe | Out-String
.\target\release\highlighter-native.exe --secondary --input-probe | Out-String
```

副屏内用 GPUI 真窗口的布局坐标投递窗口内按下、移动与抬起事件，不移动系统鼠标或激活主屏窗口。初次跳到第一万条时用 scroll_to_reveal_item 未能抵达，未度量行高度不可用。探针改用 scroll_to_end 从尾部定位，并继续对末两条正文执行实际选择。

| 验证 | 实测 |
|---|---|
| 正反向跨段、中文标点、换行、单独选中 🖼️、Shift 点击与 Shift ↑、第 9,999 至 10,000 条拖选 | 连续三轮各 20 步通过，每轮末帧仅 4 个正文布局 |
| 搜索组合态、表单、焦点与键盘回归 | 24 步通过，中文筛选仍为 2,500 条 |
| 自动化与审查 | 5 项单测和 1 项版本测试通过。覆盖组合字符、连接符表情、倒序筛选、无效行和空选区，全特性严格 Clippy 通过 |

验证范围为当前合成样本，未用本轮输入测试替代旧版同机性能对照。
