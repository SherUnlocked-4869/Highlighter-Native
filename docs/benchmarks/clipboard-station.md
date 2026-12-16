# A-04 独立窗口站创建复测 · 2026-12-16

> **历史报告，旧命令和后续安排停用。** 本报告仅覆盖当时的剪贴板流程，不再重试隔离窗口站或操作用户剪贴板。 以[新会话交接](../handoff.md)和用户实机反馈为准，不再运行测试。

**Windows 11 x64 当前会话未通过系统粘贴验收。** 三轮独立进程共 144 次创建，无一获得可核验的新站。常规探针在创建阶段退出，尚未在系统剪贴板上验证投递。此次只读取有效令牌的组启用状态和窗口站元数据，未提升权限、创建账号、改系统设置或接触用户剪贴板。

## 实机结果

父进程报告 `effective_admin=false source_visible=true`。用 [CheckTokenMembership](https://learn.microsoft.com/en-us/windows/win32/api/securitybaseapi/nf-securitybaseapi-checktokenmembership) 检查有效令牌中 Administrators 组是否启用，此结果不用于推断账号本身所属组。未输出账号、SID 或站名。

每轮串行启动 48 个同程序子进程。每项使用新进程，仅调用一次创建。进程启动方式分别为 CREATE_NO_WINDOW 和 DETACHED_PROCESS，各测平台初始化前与初始化后。每种方式和时机组合均执行下表所有单元。每个单元格记录三轮合计的错误码和次数。

| 访问掩码 | 一次性 UUID 站名 | NULL 指针 | 空字符串 |
|---|---|---|---|
| 0x02 只读属性 | 5 × 12 | 183 × 12 | 183 × 12 |
| 0x0e 增加创建桌面及访问剪贴板的权限 | 5 × 12 | 183 × 12 | 183 × 12 |
| 0x2e 再增加全局原子表权限，当前探针使用 | 5 × 12 | 183 × 12 | 183 × 12 |
| 0x2f 另加枚举桌面权限，原探针使用 | 5 × 12 | 183 × 12 | 183 × 12 |

[CreateWindowStationW](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-createwindowstationw) 对指定名称要求管理员组资格。NULL 和空字符串会根据登录会话分配名称。每项固定 CWF_CREATE_ONLY，已存在就拒绝打开。错误 5 表示拒绝访问，183 表示已存在。本机结果与这两条约束相符，无法由 183 推断既有站的身份。换进程、提前创建、改变站名和减少访问权限均未解决当前阻塞。

在同一站内新建桌面仍分享该站的剪贴板。[SetProcessWindowStation](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setprocesswindowstation) 决定进程所用窗口站，[剪贴板序列号](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getclipboardsequencenumber) 也按站维护。保留仅新建限制，不打开已有站，不切换交互桌面。

## 复测与判定

```powershell
cargo build --release --locked -p paste-lab --bin clipboard-probe
cargo test --locked -p paste-lab --bin clipboard-probe
cargo clippy --locked -p paste-lab --all-targets -- -D warnings
1..3 | ForEach-Object {
    $rows = @(.\target\release\clipboard-probe.exe --diagnose)
    $exitCode = $LASTEXITCODE
    $cases = $rows -match '^mode='
    $rows
    "unique=$(($cases | Sort-Object -Unique).Count) exit=$exitCode"
}
.\target\release\clipboard-probe.exe
.\target\release\clipboard-probe.exe --memory
```

- 编译和自动化已通过。release 构建、探针格式检查、paste-lab 全目标严格 Clippy 和探针 8 项测试通过，包括返回站名不符、交互站、来源站、非法子进程参数的拒绝测试。
- 创建诊断三轮均为 48 个不同组合、0 次通过、退出码 1。诊断子进程无绑定桌面和剪贴板调用。若某个组合出现 `verified`，说明该环境已能创建并核实新站，需按具体访问掩码再测完整流程。只读属性成功也会计入创建成功。
- 常规无参数运行依次返回 5、183，退出码 1。代码审查确认只有新站可进入后续逻辑。绑定前检查原站未变化、候选句柄和名称不同、非 WinSta0、非可见站及指定 UUID 相符。绑定后每次访问前重查进程站句柄、名称和标志，开剪贴板前核对自有窗口所属进程与线程桌面。隔离失败直接中止。
- 单独指定 `--memory` 回归一次，文本、DIB、文件清单各 100 次确认通过。该模式仅使用进程内数据，详见[投递检查](clipboard-round3.md)。

下一次在允许新建独立站的受控 Windows 11 x64 环境运行相同命令。只有无参数探针成功并取得原生 EDIT 的 100 次真实粘贴和三种格式各 100 次系统投递回执，才能确认此隔离链路。跨进程目标、权限差异、真实焦点和按键变化、并发复制及与 OCR 面板并行仍须另验。
