# 本机识字组件来源

[资源清单](resources.json)列出模型、运行库及校验值。[制包脚本](../../tools/setup/build.ps1)通过 `-OcrResources` 接收本地资源目录，默认位置为 `.tmp-ocr-resources/`。

模型来自 [RapidOCR 的 PP-OCRv4 中英移动版](https://www.modelscope.cn/models/RapidAI/RapidOCR/tree/master/onnx/PP-OCRv4)。Windows x64 运行库来自 `onnxruntime-node 1.27.0` 的 `bin/napi-v6/win32/x64/onnxruntime.dll`。许可和第三方声明取自 Microsoft ONNX Runtime v1.27.0 的 LICENSE 和 ThirdPartyNotices.txt。
