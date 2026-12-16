# A-03 · 副屏自有 EDIT 的真实 UI Automation 取词

> **历史报告，旧命令和后续安排停用。** 当时的观测仅供追溯，不能据此判定安装版的输入或识别体验。 以[新会话交接](../handoff.md)和用户实机反馈为准，不再运行测试。

2026-12-16，Windows 11 x64。一次定向实验通过。[实验用例](../../tools/paste-lab/src/bin/selection-toolbar/owned_edit.rs)默认忽略，运行前已确认副屏存在。复用[正式浮条入口](../../tools/paste-lab/src/bin/selection-toolbar.rs)的 COM 客户端配置、[取词与拒旧逻辑](../../tools/paste-lab/src/bin/selection-toolbar/uia.rs)和[窗口创建与定位](../../tools/paste-lab/src/bin/selection-toolbar/bar.rs)。此前的跨进程计时和四项纯逻辑用例均未重跑。

| 检查 | 本次证据 |
|---|---|
| 隔离 | 仅在副屏创建一个不激活的窗口及两个合成 EDIT。MTA 线程核验本进程、线程及父窗口，使用两个自有句柄调用 `ElementFromHandle`。 |
| 密码保护 | `ES_PASSWORD` 控件被原生检查和共享属性检查拒绝，未向该控件请求选区。普通 EDIT 通过显式 `IsPassword=false` 检查，未使用属性默认值。 |
| 真选区和矩形 | 普通 EDIT 中 `TextPattern.GetSelection` 返回单个非空范围。读到约定的 5 个字符，1 个可见矩形落在 EDIT 和副屏内。 |
| 切换后拒旧 | 仅向该 EDIT 发送 `EM_SETSEL`，将选区从 `[0,5)` 移到 `[8,13)`。两段合成文字相同，位置不同，原范围与矩形的联合检查拒绝沿用旧选择。 |
| 浮条 | `DwmFlush` 后窗口可见，353 × 53 物理像素，完全在副屏内，与选区不相交。验证了 `WS_EX_NOACTIVATE`，面板和浮条显示前后本 UI 线程均无活动窗口。 |

执行一次 `cargo test --locked -p paste-lab --bin selection-toolbar -- uia::owned_edit::toolbar_owned_edit_uia --exact --ignored --nocapture`。debug 测试目标编译耗时 0.63 秒，1 项通过、4 项过滤，测试框架记录 0.06 秒。启动前设置 140 秒进程树超时，UIA 等候另限 8 秒。含启动、编译、窗口清理和进程回收共 1.005 秒，无临时样本文件。

本次未调用 `GetFocusedElement`、系统剪贴板、全局输入或热键，未读外部应用正文。实验直接提供自有句柄，正式入口仍要求前台、身份、键盘焦点、剪贴板和时效复核。未覆盖真实快捷键、第三方应用兼容性、前台焦点保持、硬件点击、实际复制或端到端时延。
