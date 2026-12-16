# A-02 输入法候选定位接口验证

2026-12-16，Windows 11 x64，GPUI 0.3.0，副屏缩放 125%。已验证实窗中的 GPUI 输入接口。真实中文输入法验收仍未完成。

## 问题与修复

- 在锁定版本的 `gpui_platform_windows/src/events.rs` 中，`WM_IME_STARTCOMPOSITION` 通过 `selected_text_range(false)` 和 `bounds_for_range` 取选区矩形。Windows 后端将矩形左侧及垂直中点换成客户区物理像素，再调用 `ImmSetCompositionWindow`、`ImmSetCandidateWindow`。此前空输入时绘制的是占位文本，内容一致性检查直接返回 `None`，导致这条路径拿不到位置。
- 组合更新由 `gpui/src/window.rs` 的 `invalidate_character_coordinates` 调度。按 `gpui/src/platform.rs` 的 `PlatformInputHandler::selected_bounds` 规则，单行组合期间取组合串起点，其他时候取选区活动端。应用仅在前台且聚焦的组合输入框锚点或缩放变化时请求刷新。
- [输入框](../../apps/ui/src/input.rs) 现在对空内容返回左端插入点，忽略占位符宽度。绘制、命中、选区和候选坐标共用横向偏移，保留 2 个逻辑像素的光标宽度。编辑后尚未绘制时，按上次字体和当前文本取 GPUI 行布局，绘制后复用本帧布局。UTF-16 范围一次遍历转换，半个代理对向后对齐到有效字符边界。无额外轮询。
- 首次回放暴露了小数缩放误差。直接从上下边界相减会把 29.6 算成 29.599998，长文本滚动后光标可落在 519.60004。修复后保留布局原高，并将光标约束到可见边界内。

## 复测结果

[探针](../../apps/ui/src/input/ime_probe.rs) 通过 `ElementInputHandler` 读写合成样本，并调用 GPUI 的 `PlatformInputHandler::selected_bounds`。逐步比较编辑后立即查询与下一帧的结果，核对 UTF-16 选区、组合范围、字符反查、可见边界和本帧字形位置。窗口必须保持非激活。

下表为实窗接口返回值，单位为窗口内逻辑像素。输入区横向 28.8–521.6，顶部 72.8，行高 29.6。

| 场景 | 光标 X | GPUI 锚点 X | 横向滚动 |
| --- | ---: | ---: | ---: |
| 空输入及重新清空 | 28.800 | 28.800 | 0 |
| 中文、Emoji 和组合重音字符后 | 75.847 | 75.847 | 0 |
| 预编辑 zhong，光标在第 3 个字母后 | 103.738 | 75.847 | 0 |
| 预编辑中文 | 107.847 | 75.847 | 0 |
| 提交中文 | 107.847 | 107.847 | 0 |
| 320 个 UTF-16 码元的合成长路径末尾 | 519.600 | 519.600 | 3710.200 |
| 长路径末尾预编辑 zhong | 519.600 | 471.616 | 3758.184 |
| 提交「中」后 | 519.600 | 519.600 | 3726.200 |
| 返回行首 | 28.800 | 28.800 | 0 |

- 编译与审查通过。检查了输入框绘制裁剪、组合锚点刷新、重绘前缓存和 UTF-16 转换。UI 包通过格式检查、默认特性编译、全特性 Clippy 和 10 项单元测试、1 项版本测试。
- 副屏自动化通过。最终 Release 探针连续三轮各 12 个绘制状态、11 次重绘前测量，输出完全一致。已有输入探针 24 步、正文选区探针 60 步各复测一轮通过。
- 未测系统输入法实际弹窗、前台应用向 IMM 更新、候选按键优先级、跨屏和不同缩放切换。测试没有激活窗口、切换输入法、注入系统键盘、调用系统剪贴板或发送原生 IME 消息。后续实测仍需确认候选跟随、上屏一次、方向键及回车和 Esc 行为。

## 复现

在仓库根目录运行下列命令。仅在副屏回放，输出须包含 `passed,painted=12,before_paint=11`。

```powershell
cargo build --locked --release -p highlighter-native --features input-probe
.\target\release\highlighter-native.exe --secondary --ime-probe | Out-String
```
