# A-04 原生剪贴板文本接口

2026-12-16 · Windows 11 x64。[原生模块](../../apps/ui/src/clipboard/native.rs)只处理 CF_UNICODETEXT。默认不注册监听，不读取系统剪贴板历史，不写入文件或输出文本日志。

## 收录和关闭

- 手动收录只读当前文本。主动启用会话记录时才创建不可见的 HWND_MESSAGE 接收 WM_CLIPBOARDUPDATE。注册时记住当前序列号，忽略已有内容、零和重复序号。通知通道只携带序号，队列满时保留更新的通知，不重放旧数据。停用后移除监听并销毁消息窗口。
- 从[面板](../../apps/ui/src/clipboard.rs)发起手动请求或收到变动通知时即确定序号。后台 `collect(expected)` 沿用这个序号，排队后不可切换到更新的内容。打开前记录所有者并校验请求序号，持锁后、检查私密标记后和文本读取结束时都复核序号与所有者，避免延迟渲染标记期间内容变化。忙、内容已变、无效 UTF-16、无终止符、空串或超过 32,768 个 UTF-16 码元时直接拒绝。没有轮询、重试或降级读取其他格式。
- 先检查格式名，跳过 `ExcludeClipboardContentFromMonitorProcessing`、`Clipboard Viewer Ignore` 及带有 KeePass、Bitwarden、1Password 等标记的数据。遇到 `CanIncludeInClipboardHistory` 或 `CanUploadToCloudClipboard` 时仅接受 DWORD 1，无法确认则拒绝。格式枚举受限，未完整枚举时不收录。标记只能覆盖主动提供相应信息的来源，无法识别所有敏感内容。

## 复制

只允许用户明确要求复制的文本进入发布流程。先检查请求携带的非零序号，验证长度和内嵌空字符，备好终止符及可移动内存。确认私有内存已解锁后，用自有非空窗口持锁，比对原序号和所有者，匹配后才清空。核对本次所有权并成功写入才把内存交给 Windows。清空后若写入失败会明确提示，无法确认关闭剪贴板时也不报告成功。不自动恢复旧数据或重发。该操作本身不向外部应用发送粘贴命令。

## 验证范围

统一命令 `cargo test --locked -p highlighter-native --bin highlighter-native clipboard::` 初次编译时 GPUI 列表缺少 id，用例未启动。修正后 5 个新增用例一次通过，耗时 2.070 秒，上限 150 秒。其中 [history](../../apps/ui/src/clipboard/history.rs) 两项，本模块三项。本模块检查 UTF-16 上限和异常终止、私密标记及许可位、忽略旧事件与合并突发通知。只使用合成数据和内存通道。

上述记录早于请求序号贯穿读取、额外私密标记及解锁检查的后续修正。后者只做代码审查和定向排版，未重复执行测试。未启动系统剪贴板读写、监听、窗口站创建或真实粘贴实验。延迟渲染时来源应用可能使 GetClipboardData 等待，尚未测量。真实通知顺序、持锁竞争、第三方标记和系统发布结果仍未验收。[旧版隔离失败记录](clipboard-station.md)和[内存回执证据](clipboard-memory-overlap.md)保留。
