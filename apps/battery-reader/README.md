# Highlighter 外设电量读取器

`highlighter-battery.exe` 是单次请求的 Windows x64 命令行程序，采用 GPL-3.0-only。无需安装 Octans、X-Battery、常驻服务或浏览器扩展。只在本机访问外设，标准输出仅供调用方读取。没有命令行控制参数、配置界面、固件更新、设备设置、网络服务、设备历史或磁盘缓存。

## 来源与改动

2026-12-18、2026-12-19，Highlighter Native 项目修改。以下源码保留原作者权利，按随附的 GNU GPL 第三版提供，且不提供担保。

- [Octans](https://github.com/s0ng1v/Octans/tree/b10bd62942f56a7d76ed52123fd832ada8dccb61) 由 s0ng1v 及其贡献者开发。许可见 [Octans.LICENSE](Octans.LICENSE)。`octans/` 取自该版本的 HID 枚举、读写、标准用量、协议表、帧解码、HID++、INZONE H9、Misiom 和相关头文件。枚举额外保留当前 PnP 节点编号，G5 Max 的会话状态隔离到工作线程。未引入上游应用、用户规则、未知设备试探、自动保存规则或开机启动。
- [X-Battery](https://github.com/youmikk/X-Battery/tree/f625d449e2becc048fb59c9f2f40f23a80ae8b72) 由 youmikk 及其贡献者开发。许可见 [X-Battery.LICENSE](X-Battery.LICENSE)。`src/backends/`、`device.rs`、`devices.rs`、`hid.rs`、`proto.rs`、`snapshot.rs`、`win32.rs` 取自该版本。移除了应用、命令行、测试、设置写入入口、快照文件和诊断输出。复用枚举结果，在本次请求内接收蓝牙异步结果，缩短雷蛇查询并共用一次转发握手。2026-12-19 将上游 proto.rs 和 snapshot.rs 中实际使用的 ROG 身份与电量解析合并至 [rog.rs](src/backends/rog.rs)，按协议分组声明只读设备表，合并后端注册与快照构造，删除未使用的配置、详情及诊断代码。部分协议会在同一状态帧中返回其他字段，程序只输出设备名称、类别、电量和本次合并结果所需的元数据。
- 本目录的 `bridge.c`、`src/catalog.rs`、`src/main.rs`、构建清单及构建脚本负责绑定、调度和结果传递。Windows.Gaming.Input 手柄回退移植自 Octans。XInput 无线槽位由调用方使用 Windows 电量 API 独立读取。Windows 蓝牙属性和 DJI 麦克风也有独立快速路径。

## 读取边界

2026-12-18 实机修复。补齐 Misiom 枚举所需的 C 标准库声明，修复 Windows x64 下的指针截断。对已识别的 MCHOSE A7 V2 Ultra+ 接收器分别请求两份电量状态，仍校验设备身份、前后在线状态和连续一致的响应。按型号和 USB 标识排除共享接收器编号的 MCHOSE MagDock 底座。

一次枚举最多 128 个 HID 接口。不同物理设备最多三个 HID 任务并发，同一接收器的接口顺序处理。优先选择已匹配的专用协议，同一接收器有多个地址时保留各个槽位。没有可用值才回退到其他匹配协议。标准 HID 忽略顶层电源和电池系统，手柄回退必须唯一匹配。

只读电量可能需要先发固定的 Feature、Output、串口或蓝牙查询。部分接收器需要临时切换转发通道，Barracuda X 在退出转发得到确认后才报告读数。对容易触发灯效的共用标识沿用保护规则。程序不尝试修改 DPI、回报率、灯效、按键、配对或电源设置。被动上报设备在请求窗口中没有发包时可能没有结果。

每个结果为一行 UTF-8，依次是来源（h 或 b）、可空的 Windows 容器 ID、读取路线号、类型、0 至 100 的数值、估算标志和清除控制字符的名称，以制表符分隔。容器 ID 使用原始 16 字节按小端整数编码的 32 位十六进制字符串。调用方通过 `HL_BATTERY_ROUTES` 提供上次成功的容器与路线编号，只能调整当前已匹配路线的次序。没有传入设备路径和报文的接口。退出码 2 表示结果可能不完整。

## 构建

使用 Rust 的 x86_64-pc-windows-msvc 工具链、支持 C11 的 Visual Studio C++ 生成工具和 Windows SDK。仓库内单独构建使用 `cargo build --release --locked -p highlighter-battery`，生成的程序与主窗程序同目录。安装包附带的 `battery-source.zip` 已将工作区版本展开，解压至独立目录后可用 `cargo build --release` 构建，Cargo 将从随附的工作区锁文件中保留所需的依赖版本。
