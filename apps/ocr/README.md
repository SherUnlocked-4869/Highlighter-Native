# Native 本机文字识别

[识别进程](src/main.rs)是独立的 Rust 工作区，使用 `paddle-ocr-rs 0.6.1`、`ort 2.0.0-rc.10` 和 CPU 版 ONNX Runtime。托盘和 GPUI 通过[共用入口](../host/src/local_ocr.rs)识别图片，无需运行原版 Highlighter。识字不联网，不创建中转图片文件。

## 交付时的输入

0.9.3 安装包已包含此进程及以下六份输入。仅在明确交付时准备这些文件，不随日常开发、提交或交接构建。

- 根工作区的普通构建不包含此进程。仅需单独编译 OCR 时，在仓库根目录使用 `cargo build --locked --offline --release --manifest-path apps/ocr/Cargo.toml --target-dir target`。交付时[安装脚本](../../tools/setup/build.ps1)会在生成本次构建标识后自行调用两套工作区的锁定离线编译，需提前备齐依赖。
- [安装脚本](../../tools/setup/build.ps1)的 `-OcrResources` 指向独立资源目录，默认是仓库下的 `.tmp-ocr-resources/`。六个输入文件直接放在该目录中。模型和运行库以[资源清单](resources.json)的文件名、长度和 SHA-256 为准。安装脚本只打包清单内的文件，不会下载资源。
- 模型使用 [RapidOCR 的 PP-OCRv4 中英移动版](https://www.modelscope.cn/models/RapidAI/RapidOCR/tree/master/onnx/PP-OCRv4)。运行库取自 `onnxruntime-node 1.27.0` 的 `bin/napi-v6/win32/x64/onnxruntime.dll`。另外提供同版 Microsoft ONNX Runtime 的许可和第三方声明，使用非空 UTF-8 文本。保留上游原文。
  2026-12-17 的 0.9.3 安装包使用上述 `onnxruntime-node 1.27.0` DLL，以及 `microsoft/onnxruntime` `v1.27.0` 的 `LICENSE` 与 `ThirdPartyNotices.txt` 原文。

| 输入文件 | 安装后与程序同目录的文件 |
|---|---|
| `ch_PP-OCRv4_det_mobile.onnx` | `hl-ocr-det.onnx` |
| `ch_ppocr_mobile_v2.0_cls_mobile.onnx` | `hl-ocr-cls.onnx` |
| `ch_PP-OCRv4_rec_mobile.onnx` | `hl-ocr-rec.onnx` |
| `onnxruntime.dll` | `hl-onnxruntime.dll` |
| `onnxruntime-LICENSE.txt` | `hl-ort-LICENSE.txt` |
| `onnxruntime-ThirdPartyNotices.txt` | `hl-ort-ThirdPartyNotices.txt` |

安装清单从 7 项增至 14 项，不含安装时生成的卸载程序。安装目录仍由用户选择。[第三方声明收集脚本](../../tools/setup/collect-notices.ps1)分别读取两个工作区的锁文件和本机依赖缓存。分发产物与资源目录不提交。更新资源时保持清单、进程内文件名、安装脚本与许可同步，宿主需重新编译以纳入新摘要。

## 识别路径和资源限制

- [托盘](../host/src/local_ocr/paddle.rs)在模块和预热开关都开启时预加载。空闲 5 分钟释放。关闭预热或在其他调用进程中，首次请求时才加载，空闲 10 秒后释放。每个调用进程最多复用一个识别进程。设置页单独检查文件，打开页面不触发预热。
- 建立进程时校验模型和 DLL，拒绝重解析文件，持有只读句柄直到初始化结束。通过继承的私有管道传递 [HLO2 帧](src/protocol.rs)。取消或单次交换超时会终止对应的作业，后续请求不再读取旧管道。
- 识别输入缓冲区最多 9,000,000 字节。未缩放且不超过 300 万像素的选区保留 RGB，其余按灰度处理。普通图长边最多 3000 像素。高度超过 3000 且至少为宽度两倍时，最多保留 10800 行像素，按行间隙切成至多六段，重叠处用文字框中心归属。历史索引另用最长边 2048 像素的灰度图。
- 每段复用同一组选项，识别框按原图像素回映，右边界和下边界不包含在框内。以整张选区为单位限制 2048 个文字块、96 KiB 文本。Windows 表格和拆图另限 12000 个词、256 KiB。
- 缺少组件、初始化或通信失败时，整张选区交给 Windows OCR。30 秒后新请求可重试 PaddleOCR。有效空结果和置信度过滤不会触发第二次识别。取消、禁用和内容超限同样不会改用另一个引擎绕过限制。

识别效果、加载耗时、内存占用和安装升级体验均待用户实机确认。
