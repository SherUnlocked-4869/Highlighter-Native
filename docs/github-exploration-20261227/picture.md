# 两个小工具，让图表更好读、发图前看清成品

2026-12-27 · [总览](README.md) · 基线 `6a56739`

**先试 U05。** 收到一张折线图，图例写着“已完成”，几条线绕来绕去，很难跟到末端。点一次图例色块，就能把相近的颜色从灰底里标出来。U06 给发图的人用，提前看缩小后的说明文字和半透明边缘。两项均为调研建议，未运行应用。已核对八个上游文件的固定提交，各文件标识均与调研时的默认分支一致。

## 八个项目分别解决了哪一步

| 项目 | 可核对的机制 | 借鉴与取舍 | 直接证据 |
|---|---|---|---|
| [DaltonLens/DaltonLens](https://github.com/DaltonLens/DaltonLens) | U05 · 图表模式对高饱和样本放宽饱和度和明度容差，照顾混入底色的细线边缘。 | 提供「严格 / 近似」，点中灰色时提示改点色块中心。 | [近色阈值](https://github.com/DaltonLens/DaltonLens/blob/b37c33fe325a2a0ba9a31c3e28a83d17fe04c398/DaltonGUI/HighlightSimilarColor.cpp#L83-L107) |
| [vega/vega-lite](https://github.com/vega/vega-lite) | U05 · 选中图例后，选择状态与数据字段绑定。 | 借点击图例的动作。截图只有像素，要明确可能同时标出同色文字。 | [图例绑定](https://github.com/vega/vega-lite/blob/64c38b5a350b63b0817b214baec57c5cc278156d/site/docs/parameter/bind.md#L32-L46) |
| [michelf/sim-daltonism](https://github.com/michelf/sim-daltonism) | U05 · 单色滤镜用颜色通道加权得到灰度，按强度混合，保留透明度。 | 只把灰度用于临时阅读和比较。 | [单色滤镜](https://github.com/michelf/sim-daltonism/blob/6e00e4219205dbeae96a791be27de7b2cb082096/Filtering/Vision/Monochrome/MonochromeFilter.swift#L57-L64) |
| [clauswilke/colorblindr](https://github.com/clauswilke/colorblindr) | U05 · 同一幅统计图生成四种视图，其中一幅降低饱和度。 | 小窗里翻看同一位置，保留坐标轴和字号，不挤成四格。 | [图表并排](https://github.com/clauswilke/colorblindr/blob/90d64f8fc50bee7060be577f180ae019a9bbbb84/R/cvd_grid.R#L10-L26) |
| [aseprite/aseprite](https://github.com/aseprite/aseprite) | U06 · 导出窗口把缩放百分比放在另存副本的设置里。 | 按最终宽度输入像素，避免猜百分比。首版不记住上一次宽度。 | [副本参数](https://github.com/aseprite/aseprite/blob/a42748c7b79641a45c4356285678be1a73c21e68/src/app/ui/export_file_window.cpp#L106-L125) |
| [lovell/sharp](https://github.com/lovell/sharp) | U06 · 只指定一边可等比缩放，另有禁止放大的选项。 | 小图保持原尺寸，避免把 320 px 图硬拉到 800 px。 | [缩放约束](https://github.com/lovell/sharp/blob/c9234b9b5c8a70b272a5468b008a2c86558039c0/lib/resize.mjs#L243-L253) |
| [KDE/gwenview](https://github.com/KDE/gwenview) | U06 · 单独绘制棋盘格或纯色背景，按设备像素比和缩放对齐图像。 | 白底、深底只在查看时切换，保存仍带透明通道。 | [透明图底板](https://github.com/KDE/gwenview/blob/6ea0aa181fc63b1b19defbca11ad6f7c95f5580d/lib/documentview/alphabackgrounditem.cpp#L51-L80) |
| [GoogleChromeLabs/squoosh](https://github.com/GoogleChromeLabs/squoosh) | U06 · 支持在缩放前预乘透明度，处理后再转回普通颜色。 | 避免透明边缘带入隐藏颜色。浮点整帧的内存成本需另算。 | [透明像素缩放](https://github.com/GoogleChromeLabs/squoosh/blob/e8d35e0fb66eb16eff6fe8fc773eabcbb7128de3/codecs/resize/src/lib.rs#L100-L139) |

<a id="u05"></a>

### U05 在截图上点图例，突出相近颜色

**M · 入口**　截图历史 → 打开单张预览 →「按颜色看」。先显示全图灰度，便于看黑白打印后还能否区分各线。点图例色块或线段中心，相近像素保留原色，外沿加静止的黑白细边，其余像素转为浅灰色。轮廓提供颜色以外的辨认线索。可换色、收紧范围，按住「对照成品」暂时关闭效果。同一位置和倍率不跳动。

**已有能力与差距**　[取色](../tools-guide.txt#L183)得到单点数值，[V05](visual.md#v05)比较两点对比度。这里要的是这一种颜色在整张图上的分布。[图库画布](../../apps/ui/src/home/shots/view.rs#L332-L347)当前单击切换缩放。只有主动进入此模式才把单击交给取样，保留独立的原尺寸按钮。按[预览布局](../../apps/ui/src/home/shots/viewer.rs#L38-L65)从视口反算原像素，用[当版已合成的画面](../../apps/ui/src/home/shots.rs#L100-L132)取色，不能从淡化后的显示层取色。

**首版边界**　仅处理已完整解码的普通单图，沿用[超大图判定](../../apps/ui/src/home/shots/viewer.rs#L7-L9)，不动长图分区、双图对比或自动遮挡。未开启时不额外生成原尺寸位图。开启后只维护当前样本，替换、切版本和退出时丢弃旧结果。Esc 先退模式，再按才关预览。复制仍取[当前版本成品](../../apps/ui/src/home/shots.rs#L571-L592)，按钮写明「复制成品（不含高亮）」。不保存效果，不推断图表数据，也不把灰度预览当作某个人实际看到的颜色。

**复核与放弃条件**　合成图中，红色图例、折线及一个无关红字都用 `#D32F2F`，另放一条 `#2E7D32` 绿线。严格匹配应同时标出三处红色，压低绿线。换点绿线后效果反转。再加浅红抗锯齿边和线条交叉点，在 100% 与 150% 显示缩放下检查坐标，不能补画被遮住的线。若同色背景淹没曲线，或轮廓遮住刻度，先保留全图灰度与严格匹配，撤掉近似档或外沿。若试读仍不能更快跟到目标端点，暂缓上线。

<a id="u06"></a>

### U06 按目标宽度试读，满意后另存 PNG 副本

**M · 入口**　普通静态截图 → 更多 →「缩小另存…」。给工单或文档配图时输入 800 px，立即看到含阴影与留白的原尺寸、输出尺寸。点说明文字，以一个输出像素对应一个屏幕物理像素检查局部，切白底和深底看边缘。确认才保存新文件，取消回到同一选区。只承诺此 PNG 的效果，接收软件仍可能二次缩放。

**已有能力与差距**　[成品样式](../../apps/host/src/surface/output_style/panel.rs#L13-L14)已有 260 × 96 的[棋盘格缩略预览](../../apps/host/src/surface/output_style/panel.rs#L160-L196)。[分享前复核](../tools-guide.txt#L177-L178)用于检查遮挡后复制白底图。两处都保留。这里从 [Snapshot::finished](../../apps/host/src/surface/dib.rs#L160-L202) 取得含标注和遮挡的最终像素，按[样式计算后的宽高](../../apps/host/src/surface/output_style.rs#L71-L100)缩放。试读区和[PNG 编码](../../apps/host/src/surface/save.rs#L149-L164)共用同一份缩小结果，底板不会写进去。

**首版边界**　等比缩小，目标宽度大于原图时显示「保持原尺寸」。只导出平面 PNG。沿用[目标文件保护](../../apps/host/src/surface/export/file.rs#L153-L179)，同名换新名。普通另存可能[追加历史并关闭编辑器](../../apps/host/src/surface/export.rs#L36-L54)，新入口需明确走独立副本，不新增历史、不覆盖已有文件、不清空草稿、不写剪贴板。尺寸变化时只处理最后一次输入，选区或成品版本改变则取消旧预览。超出处理预算或样式溢出时保留原编辑状态，说明原因。以 3840 × 2160 缩到 800 × 450 为例，整幅四通道浮点输入单独就需 126.56 MiB，输出像素按每通道 1 字节仅约 1.37 MiB。可试逐行处理，不能照搬整幅浮点缓冲。

**复核与放弃条件**　含留白的 1600 × 900 成品选 800 px 得 800 × 450。320 px 宽图选 800 px 不变。把不透明蓝与全透明红各一个像素等权缩成一个像素，结果应为约半透明蓝，深浅底上均无紫边。更换预览底色后解码输出逐像素一致。再用细字、箭头、实心遮挡、重名和取消验证。若试读与输出不一致、原图有被改写的风险，或正常保存的峰值内存因该功能上升，先停用副本导出。
