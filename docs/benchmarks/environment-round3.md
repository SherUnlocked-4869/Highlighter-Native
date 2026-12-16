# A-01 同机对照环境 · 2026-12-16

> **历史报告，旧命令和后续安排停用。** 阶段 A 只记录当时的样机表现，产品开发不再等待该阶段通过。 以[新会话交接](../handoff.md)和用户实机反馈为准，不再运行测试。

2026-12-16 12:46（UTC+8）在本机连续采样三次，release 结果一致。仅说明采样时的配置。前两轮没有同步记录这些字段，不能据此补认旧数据的环境。

## 实测摘要

| 项目 | 读数 |
|---|---|
| 系统 | Windows 11 Professional x64，26H2，26300.10251 |
| CPU | AMD Ryzen 7 9850X3D 8-Core Processor，16 个活动逻辑处理器 |
| 内存 | 物理安装 48 GiB，系统可见 50,627,760,128 字节，约 47.151 GiB |
| 当前电源计划 | 平衡。未锁定功耗，也未观测实时频率或电源模式覆盖 |
| NVIDIA GeForce RTX 5070 Ti | 驱动 32.0.16.2140，DXGI 枚举序号 0 |
| AMD Radeon(TM) Graphics | 驱动 32.0.21042.62 |
| GameViewer Virtual Display Adapter | 驱动 15.6.5.199，未映射到活动显示器 |

| 屏幕 | 当前物理矩形（左、上、右、下） | 尺寸 | 模式刷新率 | 有效 DPI | 缩放 | GDI 和 DXGI 输出适配器 |
|---|---|---|---|---|---|---|
| 主屏 | (0, 0, 3840, 2160) | 3840 × 2160 | 160 Hz | 144 | 150% | RTX 5070 Ti |
| 副屏 | (3840, −170, 5280, 2390) | 1440 × 2560 | 144 Hz | 120 | 125% | RTX 5070 Ti |

## 复现与边界

```powershell
cargo build --locked --release -p hl-bench --bin environment
cargo test --locked -p hl-bench --bin environment
.\target\release\environment.exe
```

- 以系统原生接口查询字段。只向标准输出写 JSON，不改变电源计划或显示参数，不记录机器名、账户名、路径、GUID、设备序列号或自定义电源方案名称。一次运行结束即退出，建议每组测量前后分别留存结果。
- 通过 [EnumDisplaySettingsW](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-enumdisplaysettingsw) 查询当前模式，核对显示器矩形与设备映射。使用每屏一个从未显示和激活的临时窗口查询 [GetDpiForWindow](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getdpiforwindow)，随后立即销毁。刷新率是系统报告的整数模式值，实际呈现间隔、可变刷新率、混合 DPI 拖动和跨屏交互仍需专项测量。
- WMI 的视频控制器查询列出 AMD 144 Hz，但未提供可靠的屏幕映射。这里按显示器设备名在 GDI 与 DXGI 两条路径分别核对。DXGI 首项用于描述 [D3D11 默认适配器规则](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-d3d11createdevice)。本工具未向 GPUI 或 WGC 查询其设备，`application_render_adapter` 保留 null。应用可能自行选择设备。双显卡主机不能替代独立集显机的实测。
- 格式、严格 Clippy、release 编译与两项单测通过。三轮运行均核对物理宽高、缩放、两种输出映射和脱敏字段，无可见窗口。
