# A-04 内存投递与同一 Windows OCR 请求

> **历史报告，旧命令和后续安排停用。** 本报告仅覆盖当时的剪贴板流程，不再重试隔离窗口站或操作用户剪贴板。 以[新会话交接](../handoff.md)和用户实机反馈为准，不再运行测试。

2026-12-16 · Windows 11 x64。**一次 Windows OCR 请求在途期间，三种格式的进程内 WM_PASTE 各确认一次。** 仅验证自有消息窗口和内存数据。系统剪贴板、原生 EDIT 粘贴及外部应用仍未验收。

## 实现和边界

[专用入口](../../tools/paste-lab/src/bin/clipboard-probe.rs) `--memory-overlap` 直接进入[内存验证](../../tools/paste-lab/src/bin/clipboard-probe/receiver.rs)。该入口不接收外部存储参数，不创建独立窗口站，不打开或查询系统剪贴板。两个 HWND_MESSAGE 分别作发布者与接收者，均不可见。只发送同进程 WM_PASTE，无按键注入。

- 使用与 [Windows OCR 第三轮](ocr-round3.md)共用的[合成图卡](../../tools/paste-lab/src/ocr_sample.rs)，白底 Arial 54 像素的 `012345`，480×100 Gray8，像素指纹一致。调用一次 RecognizeAsync。
- 在内存中依次发布 [CF_UNICODETEXT、CF_DIB 和 CF_HDROP](../../tools/paste-lab/src/bin/clipboard-probe/packet.rs)。每次投递使用单次票据，检查自有目标、发布者、模拟序列号、格式和预期长度的全部字节。不打开文件列表中的合成路径。
- 每次发送前及收到回执后都读取同一异步请求的状态。六次状态都必须是 Started（0）。最后要求状态为 Completed（1）且 OCR 原文严格相等。若提前完成、未确认或文本不符则失败，无重发。

## 本次唯一一次运行

使用 `cargo build --locked -p paste-lab --bin clipboard-probe --bin ocr-bench` 构建两个 debug 工具，再运行 `target\debug\clipboard-probe.exe --memory-overlap`。合计限时 175 秒，构建和运行约 3.51 秒，退出码 0，临时输出已清理。运行结果如下。

```text
mode=memory_only chart=digits54 fingerprint=c802ac61174147e4 ocr_requests=1
format=13 bytes=22 sequence=2 before=0 ack=Ok(true) consumed=true after=0 inflight=true
format=8 bytes=56 sequence=3 before=0 ack=Ok(true) consumed=true after=0 inflight=true
format=15 bytes=112 sequence=4 before=0 ack=Ok(true) consumed=true after=0 inflight=true
ocr_status=1 exact=true text="012345"
```

Started 只说明异步请求尚未完成，不能定位推理线程的实际执行区间。此次没有重跑[既有 900 次内存投递](clipboard-round3.md)或 300 次编辑框并发实验，未验证真实用户新复制、跨进程焦点、权限差异和界面延迟。[窗口站创建失败](clipboard-station.md)仍保留。
