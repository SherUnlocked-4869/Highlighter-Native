# 性能对照与历史记录

[2026-12-27 用量账本修复与代码精简](optimization-20261227.md) · [28 个场景的中位数与 P95](optimization-20261227.csv)

[工具栏对照图](../capture-toolbar/preview.jpg) · [主窗总览](../navigation-redesign/preview.png) · [分页面设计图](../navigation-redesign/) · [第二版设计图](../navigation-redesign/v2/)

[早期 0.9.3 安装包路径和校验值](setup-093.csv)来自当时的交付记录。部分文件已不在本机。

## 划词工具

[新网页首次划词与 Winc 选区识别](selection-first-page-and-winc.md)记录了用户授权的本机隔离窗口验证、浏览器新页面对照、两种 OCR 引擎的识别结果和资源开销。另附[离线网页样本](selection-web-sample.html)。

## 0.9.3 评审优化

| 记录 | 主要内容 |
|---|---|
| [第二批 B](review-batch-b-20261219.md) | 设置请求次数、50 次图片解码与释放、录屏项目锁 |
| [第三批 C](review-batch-c-20261219.md) | 截图历史增量维护、划词回环停止、单项编辑保存 |
| [第四批 D](review-batch-d-20261219.md) | 既有数据核对、未测项、离线统计工具和输入约定 |

## 早期样机

本节资料供追溯早期样机使用。用户已在实机试用后反馈五项问题。构建和交付范围见[进度记录](../progress.md)。

| 历史资料 | 阅读时注意 |
|---|---|
| [托盘](tray-tools.md) · [宿主与界面](host-ui-lifetime.md) | 副屏是当时的开发环境。安装后应显示真实首页，菜单应靠近点击位置 |
| [截图手势](capture-gesture.md) · [保存](screenshot-save.md) | 当时覆盖的操作有限 |
| [贴图穿透](pin-pass-guard.md) · [显示器切换](pin-display-transition.md) | 用户已遇到自动穿透。每张图均应默认可操作，穿透只能由用户逐张开启 |
| [划词](selection-toolbar.md) · [剪贴板](clipboard-native.md) | 只代表相应版本和场景。用户实机使用反馈优先 |
| [阶段 A 汇总](stage-a.md) · [第五轮记录](stage-a-round5.md) | 保留当时的成功、失败和未完成状态，均不作为后续开发的前提 |

记录仅对应当时的版本和环境。
