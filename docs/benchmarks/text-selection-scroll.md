# A-02 越界拖选与可访问性复测 · 2026-12-16

> **历史报告，旧命令和后续安排停用。** 当时的观测仅供追溯，不能据此判定安装版的输入或识别体验。 以[新会话交接](../handoff.md)和用户实机反馈为准，不再运行测试。

接续[首轮正文选择](text-selection-stage-a.md)。此次保留原 20 步操作，并将探针扩展到 60 步。

## 行为和资源

- 仅在正文拖选且指针越过视口上下边缘时请求下一帧。沿用 GPUI 的列表滚动和当前帧正文布局，选区端点限制在视口，速度上限为每秒 1,500 逻辑像素，单帧计算时间上限 50 毫秒。
- 只允许一个待执行滚动回调。释放鼠标、失去按键状态、列表失焦、窗口失活或清空选区时停止拖动。重新进入视口时保留拖动但停止滚动。列表不能继续移动时也停止续帧。没有常驻定时器。UIA 观察专用的 6 秒单次等待仅存在于诊断特性中。
- 列表说明区分整行选择和正文选择。被选中的可见消息通过 FullDescription 暴露字素范围，换行计作一个字符，表情变体或组合序列按完整字素计数。选中文字不会因范围检查被发送到系统剪贴板。

## 复测方法

```powershell
cargo build --locked --release -p highlighter-native --features input-probe
.\target\release\highlighter-native.exe --secondary --selection-probe | Out-String
.\target\release\highlighter-native.exe --secondary --input-probe | Out-String
.\target\release\highlighter-native.exe --secondary --selection-probe --hold-selection
```

前两项向自有副屏 GPUI 窗口派发进程内事件。第三项在两条正文之间完成拖选后保留 6 秒供外部读取。本机用临时 Rust 读取器只定位本次创建且 PID 匹配的窗口。先从 IUIAutomation::ElementFromHandle 得到根节点，再枚举自有后代节点并读取 IUIAutomationElement6::CurrentFullDescription。

| 副屏回放 | 结果 |
|---|---|
| 3 轮各 60 步，初始在尾部向上越界 | 3 轮顶部索引均从 9996 减至 9990，覆盖 9 条消息正文 |
| 松开、向下拖动再进入视口 | 松开后保留 9 条消息的选区并停止，向下拖动后顶部索引回升至 9993，重新进入视口时仍在拖动且不再滚动 |
| 焦点切换到搜索、末尾越界 | 焦点切换后取消拖动和滚动，末尾无法再滚动时停止续帧。末帧正文布局 4 条 |
| 同一选区相隔约 440 ms 读取两次 UIA | 列表显示第 1 至 2 条消息的正文，第一条为第 11 至 20 个字符，第二条为第 1 至 21 个字符 |
| 原输入测试和开发检查 | 24 步通过，7 项单测和版本测试通过，全特性严格 Clippy 与格式检查通过 |

实机自动化使用未激活的副屏窗口。未控制系统鼠标，未实际切换系统前台窗口验证失活，不代表系统级鼠标捕获、真实读屏播报、UIA TextPattern 范围编辑或系统剪贴板链路已验收。
