# A-05 · 录制前验证编码器降级

> **历史报告，旧命令和后续安排停用。** 保留当时的结果与未解决问题，不再追查两小时录制故障或等待八小时托盘结果。 以[新会话交接](../../handoff.md)和用户实机反馈为准，不再运行测试。

2026-12-16，Windows 11 x64。[编码器选择](../../../apps/recorder/src/bin/motion/encoder.rs)只影响 motion-lab。原硬编探测固定用横屏 60 Hz 和空输出，失败时直接选 VP8，直到开始录制才会知道备选是否可用。

## 处理规则

- 录制前用 4 帧合成 1080×1920 BGRA，按请求帧率执行相同的旋转、像素转换、GOP 和编码参数，WebM 输出到空设备。单个编码器探测限时 5 秒。未启动 WGC，未写视频文件。
- 自动模式先尝试 av1_nvenc，非零退出或超时后才试 libvpx。显式 `--software` 跳过硬编。记录选择原因和退出码。创建进程或分配作业对象失败直接报错。备选不可用则停止，避免无可用编码器时仍打开图卡。
- 不在录制中更换编码器。已有部分录制仍按[异常收尾规则](../../progress.md)保留，失败不能改判为成功。

## 定向验证

一次 `cargo test --locked -p hl-recorder --bin motion-lab encoder::unavailable_encoder_fallback -- --ignored --exact --nocapture`，上限 85 秒，含测试目标编译共 3.00 秒。1 项通过，11 项过滤。两次不同故障来自显式注入的不存在的编码器名称，FFmpeg 分别返回 Encoder not found。实际 libvpx 完成了中间的 4 帧编码。

```text
route=fallback_after_missing_test_encoder_exit_-1129203192 selected=libvpx
expected_error=no encoder available: requested_software, missing_test_software_exit_-1129203192
```

此验证仅覆盖编码器选择与拒绝启动。未触发物理显卡重置、驱动异常、实际超时或录制中断。先前[并行预览实测](live-preview.md)在本次改动前完成，未再次开窗或重录。
