# A-04 剪贴板投递检查 · 2026-12-16

> **历史报告，旧命令和后续安排停用。** 本报告仅覆盖当时的剪贴板流程，不再重试隔离窗口站或操作用户剪贴板。 以[新会话交接](../handoff.md)和用户实机反馈为准，不再运行测试。

**真实系统剪贴板链路未通过验收。** 当前 Windows 11 x64 会话中，显式站名创建返回错误 5，系统命名且要求仅新建时返回 183。无参数运行以状态码 1 退出，未调用 EmptyClipboard 或 SetClipboardData。依据 [CreateWindowStationW](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-createwindowstationw) 和 [GetClipboardSequenceNumber](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getclipboardsequencenumber) 的约定，现有窗口站内再建桌面无法提供独立的剪贴板。保留两条创建路径的 CWF_CREATE_ONLY，并检查站名、站句柄、非交互标志及发布窗口所属进程和桌面。没有提权或创建账户。

## 两种运行方式

```powershell
cargo build --release --locked -p paste-lab --bin clipboard-probe
cargo test --locked -p paste-lab --bin clipboard-probe
1..3 | ForEach-Object { .\target\release\clipboard-probe.exe --memory }
.\target\release\clipboard-probe.exe
```

- 显式传入 `--memory` 时仅使用进程内 HGLOBAL 和两个自有 Win32 消息窗口，不访问系统剪贴板。轮流选择目标，发出 WM_PASTE，接收窗口核对目标、格式、所有者、序列号及预期字节后返回确认。一次性票据在投递前消费，收到不确定回执时禁止重发。每次另验证切换目标、重复提交、目标关闭，以及另一个模拟发布者抢先更新后旧粘贴与旧发布均取消，新样本保持不变。
- 无参数时只有成功新建并核验非交互窗口站才允许操作其剪贴板。先向两个原生 EDIT 控件交替投递 100 次文本，并检查另一个编辑框为空。随后同一组消息窗口经私有站传递三种格式。写入前持有剪贴板锁重查所有者和序列号。未确认收到时直接失败。隔离失败不会自动切换模式。
- [标准格式](https://learn.microsoft.com/en-us/windows/win32/dataxchg/standard-clipboard-formats)样本含中文、表情及组合字符，2×2 的 32 位 DIB，两个 UTF-16 合成路径组成的 [DROPFILES](https://learn.microsoft.com/en-us/windows/win32/api/shlobj_core/ns-shlobj_core-dropfiles) 列表。没有创建或访问样本路径对应的文件。

## 自动化与本机结果

格式、严格 Clippy、release 编译及 6 项探针测试通过。测试用 DragQueryFileW 回读两个路径，GDI 渲染到内存位图后读回四个像素，同时覆盖共享站拒绝、序列号和所有者分别变化、回执失败禁止重发、消息窗口投递。

内存模式三轮各 300 次，三种格式每轮各 100 次，合计 900 次确认。切换、重复、关闭、保留新复制四类检查分别通过 900 次，无失败。下表每格为当轮 p50 / p95 / 最大值，单位微秒。计时从开始提交一次性票据到同线程接收窗口确认返回，未含格式构造、发布、系统剪贴板、外部进程、按键和呈现。同期有其他开发任务，仅作诊断。

| 样本 | 第一轮 | 第二轮 | 第三轮 |
|---|---|---|---|
| CF_UNICODETEXT | 6.80 / 9.40 / 50.50 | 6.75 / 8.40 / 44.10 | 6.35 / 8.70 / 49.40 |
| CF_DIB | 5.40 / 20.60 / 78.30 | 5.30 / 16.70 / 58.60 | 6.80 / 8.00 / 46.20 |
| CF_HDROP | 6.45 / 7.90 / 43.60 | 7.40 / 11.60 / 50.80 | 6.90 / 10.80 / 55.70 |

仍需在可新建隔离站的环境验证系统发布与 native EDIT 实际接收、跨进程目标、权限与焦点切换、长按 Ctrl、真实并发复制、面板和 OCR 同时工作。进程内投递数据不能替代上述结果。
