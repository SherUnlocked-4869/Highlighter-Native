//! A search hit identifies an existing control. Never activate it when
//! navigating to it, including the two clipboard deletion controls.
use super::*;
use std::{cell::Cell, time::Duration};

pub(super) const RESULT_PAGE: usize = 12;

// Source keys remain stable across language changes. Commands always carry
// the host ID, including when the action caption changes with runtime state.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Anchor {
    Page,
    Field(&'static str),
    Link { label: &'static str, target: &'static str },
    Command(usize),
}

#[derive(Clone, Copy)]
pub(super) struct Hit {
    pub route: Route,
    pub anchor: Anchor,
    pub caption: &'static str,
}
impl Hit {
    pub(super) fn target(self) -> &'static str {
        match self.anchor {
            Anchor::Link { target, .. } => target,
            _ => self.caption,
        }
    }

    pub(super) fn path(self) -> String {
        let route = self.route;
        if matches!(self.anchor, Anchor::Link { .. }) {
            format!("{} ↗ {}", tr("设置"), tr(route.label()))
        } else if route.0 == 0 && route.1 != SHORTCUTS_TAB && self.anchor != Anchor::Page {
            format!("{} › {}", tr("快捷操作"), tr(TABS[route.1]))
        } else if route.settings() {
            format!("{} › {}", tr("设置"), tr(route.label()))
        } else {
            format!("{} › {}", tr("主窗"), tr(route.label()))
        }
    }
}

pub(super) fn terms(key: &str) -> String {
    if let Some((en, tw)) = platform_win::locale::search_names(key) {
        format!("{key} {en} {tw}").to_lowercase()
    } else {
        key.to_lowercase()
    }
}

impl Home {
    pub(super) fn find_hits(&self, query: &str) -> Vec<Hit> {
        let mut tokens = Vec::new();
        for token in query.split_whitespace() {
            if !tokens.contains(&token) { tokens.push(token); }
            if tokens.len() == 8 { break; }
        }
        let mut entries = Vec::new();
        let mut paths = std::collections::HashMap::new();
        let mut add = |route: Route, anchor: Anchor, detail: &str| {
            let name = match anchor {
                Anchor::Page => route.label(),
                Anchor::Field(key) => key,
                Anchor::Link { label, .. } => label,
                Anchor::Command(cmd) => {
                    let Some((_, row)) = quick_commands().find(|(_, row)| row.0 == cmd) else { return };
                    row.1
                }
            };
            let caption = terms(name);
            let description = detail.to_lowercase();
            let path = paths.entry(route).or_insert_with(|| {
                let section = if route.settings() { "设置" } else { "主窗" };
                let group = match route.group() {
                    "应用" => "应用 應用程式 application".to_owned(),
                    group => terms(group),
                };
                format!("{} {group} {} {}", terms(section), terms(route.label()), route.aliases().to_lowercase())
            });
            let sources = [caption.as_str(), description.as_str(), path.as_str()];
            let score: Option<usize> = tokens.iter().map(|token| {
                sources.iter().enumerate().filter_map(|(index, source)| {
                    let offset = source.find(*token)?;
                    Some(index * 1000 + source[..offset].encode_utf16().count())
                }).min()
            }).sum();
            if let Some(score) = score {
                let tier = if query == name.to_lowercase() || query == tr(name).to_lowercase() {
                    0
                } else if matches!(anchor, Anchor::Command(cmd) if query == old_action_name(cmd).to_lowercase()) {
                    1
                } else if score < 1000 { 2 } else { 3 };
                entries.push(((tier, score), Hit { route, anchor, caption: name }));
            }
        };
        for (route, _) in navigation::pages() {
            add(route, Anchor::Page, "");
        }
        for (route, label, target) in navigation::settings_links() {
            let keywords = match target {
                "录制参数" => "录制 录影 视频 screen recording settings",
                "数据来源与统计设置" => "来源 sources coverage 数据源",
                _ => "",
            };
            let detail = format!("{} {} {} {keywords}", terms("设置"), terms("工具"), terms(target));
            add(route, Anchor::Link { label, target }, &detail);
        }
        for (group, (cmd, _, desc, _)) in quick_commands() {
            let state_labels = match cmd {
                RECORD_TOGGLE => ["开始全屏录制", "取消录制", "停止录制"],
                RECORD_TOGGLE_PAUSE => ["暂停录制", "继续录制", ""],
                TOGGLE_PROXY => ["启动翻译代理", "停止翻译代理", ""],
                _ => ["", "", ""],
            };
            let detail = format!("{} {} {} {}", terms(desc), terms(old_action_name(cmd)),
                state_labels.map(terms).join(" "),
                if matches!(cmd, REGION_FAST | REGION_SAVE_AS) { "其它 其他 other" } else { "" });
            if group != SHORTCUTS_TAB {
                add(Route(0, group), Anchor::Command(cmd), &detail);
            }
            let chord: &str = KEY_COMMANDS.iter()
                .position(|&key| key == cmd)
                .filter(|&i| self.keys[i] as u32 != 0)
                .map(|i| self.key_labels[i].as_ref())
                .unwrap_or("");
            add(Route(0, SHORTCUTS_TAB), Anchor::Command(cmd),
                &format!("{detail} {chord} 快捷键 热键 快速鍵 熱鍵 hotkeys shortcuts"));
        }
        for (page, tab, name) in [
            (0, 1, "桌面工具"),
            (5, 0, "更新源地址"),
            (1, 0, "启用自动划词"),
            (1, 0, "剪贴板兼容模式"),
            (1, 0, "搜索引擎"),
            (1, 0, "内置功能设置"),
            (1, 0, "保存划词工具设置"),
            (1, 0, "功能与顺序"),
            (1, 0, "翻译提示词"),
            (1, 0, "解释提示词"),
            (1, 0, "翻译原语言"),
            (1, 0, "翻译目标语言"),
            (1, 0, "翻译思考强度"),
            (1, 0, "解释思考强度"),
            (1, 0, "划词追问"),
            (1, 0, "追问轮数"),
            (1, 0, "保存对话到本地"),
            (1, 0, "自定义 AI 功能"),
            (1, 0, "跳转 · 打开链接"),
            (1, 0, "单行复制"),
            (1, 0, "查历史"),
            (1, 0, "收录"),
            (2, 0, "启用剪贴板历史"),
            (2, 0, "暂停记录"),
            (2, 0, "保存剪贴板设置"),
            (2, 0, "记录文本与链接"),
            (2, 0, "记录静态图片"),
            (2, 0, "记录复制的文件（仅保存路径）"),
            (2, 0, "普通记录数量上限"),
            (2, 0, "普通记录保留天数"),
            (2, 0, "容量与保留"),
            (2, 0, "排除应用"),
            (2, 0, "打开剪贴板历史"),
            (2, 0, "清空普通记录"),
            (2, 0, "清空全部记录（含置顶）"),
            (3, 0, "截图导出目录"),
            (3, 0, "截图历史存储目录"),
            (3, 0, "文件命名模板"),
            (3, 0, "序号跨截图保留"),
            (3, 0, "水印文字"),
            (3, 0, "水印不透明度"),
            (3, 0, "水印附加日期"),
            (3, 0, "截图选区遮罩"),
            (3, 0, "双击复制截图"),
            (3, 0, "截图快门音"),
            (3, 0, "截图带光标"),
            (3, 0, "截图时隐藏主界面"),
            (3, 0, "截图工具栏显示取色"),
            (3, 0, "复制后自动保存"),
            (3, 0, "保存时使用导出目录"),
            (3, 0, "长截图默认方向"),
            (3, 0, "记录截图历史"),
            (3, 0, "历史数量上限"),
            (3, 1, "识别模型"),
            (3, 1, "运行状态"),
            (3, 1, "文字方向检测"),
            (3, 1, "启动时预热 OCR"),
            (3, 1, "最低置信度"),
            (3, 1, "识别后操作"),
            (3, 2, "贴图滚轮缩放步进"),
            (3, 2, "滚轮调透明度"),
            (6, 0, "截图标签与搜索"),
            (6, 0, "批量导出和删除截图"),
            (6, 0, "导出 PDF"),
            (6, 0, "识别图中文字"),
            (2, 0, "隐藏后释放面板"),
            (2, 0, "原件容量上限"),
            (2, 0, "磁盘软上限"),
            (2, 0, "缩略图容量上限"),
            (4, 0, "支持图像输入"),
            (4, 0, "供应商与 API 密钥"),
            (4, 0, "添加供应商"),
            (4, 0, "API 地址"),
            (4, 0, "API 协议"),
            (4, 0, "自定义请求头"),
            (4, 0, "模型目录"),
            (4, 0, "模型 ID"),
            (4, 0, "支持图像输入"),
            (4, 0, "上下文长度"),
            (4, 0, "最大输出"),
            (4, 0, "支持思考模型"),
            (4, 0, "思考强度"),
            (4, 0, "请求超时"),
            (4, 0, "请求路径"),
            (4, 0, "模型列表路径"),
            (4, 0, "保存供应商配置"),
            (4, 2, "默认翻译目标语言"),
            (4, 2, "最大 Token"),
            (4, 2, "Temperature"),
            (4, 1, "功能模型"),
            (4, 2, "默认参数"),
            (7, 0, "主题"),
            (7, 0, "主色"),
            (7, 0, "圆角"),
            (7, 0, "紧凑布局"),
            (7, 0, "减少动态效果"),
            (7, 0, "皮肤图片路径"),
            (7, 0, "皮肤透明度"),
            (7, 0, "自定义 CSS"),
            (7, 0, "界面语言"),
            (7, 0, "界面缩放"),
            (STARTUP_PAGE, 0, "开机自动启动"),
            (STARTUP_PAGE, 0, "启用系统托盘"),
            (STARTUP_PAGE, 0, "游戏模式"),
            (DIAGNOSTICS_PAGE, 0, "运行日志"),
            (3, 1, "启用文字识别"),
            (4, 0, "启用翻译"),
            (4, 0, "启用 AI"),
            (8, 0, "软件数据目录"),
            (PROXY_PAGE, 0, "代理状态"),
            (PROXY_PAGE, 0, "随 Highlighter 启动"),
            (PROXY_PAGE, 0, "端口"),
            (PROXY_PAGE, 0, "监听地址"),
            (PROXY_PAGE, 0, "上游 API 地址"),
            (PROXY_PAGE, 0, "沉浸式翻译配置"),
            (8, 0, "备份模块"),
            (8, 0, "单文件加密备份"),
            (8, 0, "备份密码"),
            (8, 0, "导出单文件"),
            (8, 0, "导入单文件"),
            (8, 0, "备份目标目录"),
            (8, 0, "备份来源目录"),
            (8, 0, "外部截图历史目录"),
            (8, 0, "创建目录备份"),
            (8, 0, "预览备份"),
            (8, 0, "恢复备份"),
            (DIAGNOSTICS_PAGE, 0, "预览诊断信息"),
            (DIAGNOSTICS_PAGE, 0, "导出诊断包"),
            (6, 0, "清空截图历史"),
            (DIAGNOSTICS_PAGE, 0, "恢复默认设置"),
            (10, 0, "运行状态"),
            (10, 0, "打开本地搜索"),
            (10, 0, "匹配路径"),
            (10, 0, "单次结果上限"),
            (10, 0, "自动启动内置 Everything"),
            (10, 0, "搜索分类"),
            (11, 0, "当前状态"),
            (11, 0, "录制目标"),
            (11, 0, "区域录制"),
            (11, 0, "录制显示器"),
            (11, 0, "录制窗口"),
            (11, 0, "帧率"),
            (11, 0, "画质"),
            (11, 0, "系统声音"),
            (11, 0, "系统音量"),
            (11, 0, "麦克风"),
            (11, 0, "麦克风设备"),
            (11, 0, "麦克风音量"),
            (11, 0, "鼠标高亮"),
            (11, 0, "倒计时"),
            (11, 0, "保存位置"),
            (11, 0, "录制保存目录"),
            (11, 0, "选择录制保存目录"),
            (11, 0, "恢复默认目录"),
            (11, 0, "开始录制"),
            (11, 0, "开始区域录制"),
            (11, 0, "停止录制"),
            (11, 0, "打开保存目录"),
            (11, 0, "中断录制恢复"),
            (11, 0, "恢复中断录制"),
            (11, 0, "录制项目"),
            (11, 0, "内置播放器"),
            (11, 0, "剪辑与导出"),
            (11, 0, "系统音轨"),
            (11, 0, "麦克风音轨"),
            (11, 0, "标注文字"),
            (11, 0, "添加标注"),
            (11, 0, "删除标注"),
            (11, 0, "分析空闲片段"),
            (11, 0, "最近录制"),
        ] {
            let keywords = match name {
                "Temperature" => "温度 溫度",
                "模型目录" => "添加模型 获取可用模型 add model fetch models 新增模型",
                "桌面工具" => "其它 其他 other",
                "清空截图历史" => "清除截图历史 系统与数据 系统数据 clear history",
                "快捷键" => "热键 熱鍵 hotkeys shortcuts",
                "界面语言" => "简体中文 繁体中文 簡體中文 繁體中文 英文 英語 中文 English language locale Chinese simplified traditional zh-CN zh-TW en-US 介面語言",
                "主题" => "外观 深色 浅色 跟随系统 外觀 淺色 跟隨系統 appearance dark light system",
                "减少动态效果" => "动画 减少动效 过渡 无障碍 reduce motion animation",
                "主色" | "圆角" | "紧凑布局" => "外观",
                "皮肤图片路径" | "皮肤透明度" => "外观 背景 壁纸 图片 不透明度 skin",
                "自定义 CSS" => "外观 皮肤 样式 配色 css",
                "代理状态" | "随 Highlighter 启动" | "端口" | "监听地址"
                | "上游 API 地址" | "沉浸式翻译配置" => "翻译服务 代理 Index-Translate proxy",
                "开机自动启动" => "启动与托盘 开机自启 登录",
                "启用文字识别" => "通用 功能模块 插件 文本识别 OCR general modules",
                "启用翻译" | "启用 AI" => "通用 功能模块 插件 general modules",
                "备份模块" => "本地备份与恢复 剪贴板 截图 对话 设置",
                "单文件加密备份" | "备份密码" | "导出单文件" | "导入单文件" =>
                    "备份 恢复 加密 密码 備份 還原 密碼 password archive backup encrypted hnbackup",
                "备份来源目录" => "删除未完成备份 清理中断 备份恢复目录",
                "创建目录备份" => "创建备份 建立備份 本地备份 导出 backup",
                "预览备份" => "检查备份 校验",
                "恢复备份" => "还原 导入 restore",
                "导出诊断包" => "本地诊断 ZIP",
                "启用自动划词" => "启用划词工具栏 自动划词",
                "翻译原语言" | "翻译目标语言" => "语言方向 自动检测",
                "排除应用" => "隐私 忽略应用",
                "记录文本与链接" => "记录文本和链接",
                "记录静态图片" => "记录图片",
                "记录复制的文件（仅保存路径）" => "记录文件",
                "打开剪贴板历史" => "打开历史面板 刷新",
                "保存时使用导出目录" => "快速保存到截图导出目录 一键快速保存",
                "搜索引擎" => "Bing 百度 Google",
                "识别图中文字" => "OCR 索引",
                "水印文字" | "水印不透明度" | "水印附加日期" => "watermark",
                "截图快门音" => "声音 音效 静音 快门 shutter",
                "截图带光标" => "鼠标 指针 光标 cursor",
                "截图时隐藏主界面" => "截图时包含主界面",
                "文件命名模板" => "文件名 name template",
                "识别模型" | "运行状态" if page == 3 => "文本识别 文字识别 PaddleOCR v4 简体中文 英文 Windows OCR 语言包 回退 fallback language pack",
                "文字方向检测" => "文本识别 文字识别 OCR PaddleOCR 角度 旋转 方向偵測 orientation angle rotation",
                "启动时预热 OCR" => "文本识别 文字识别 PaddleOCR 热启动 熱啟動 预热 預熱 hot start preload warmup",
                "最低置信度" => "文本识别 文字识别 OCR PaddleOCR 最小置信度 信賴度 阈值 過濾 confidence threshold",
                "识别后操作" => "截图 文本识别 OCR 复制全部文本 关闭截图",
                "贴图滚轮缩放步进" => "固定到屏幕 鼠标 zoom pin",
                "滚轮调透明度" => "贴图 Ctrl 鼠标 透明度 opacity",
                "截图导出目录" => "保存目录 save directory",
                "截图历史存储目录" => "历史目录 保存路径 history directory",
                "运行状态" if page == 10 => "服务 连接 状态 服务状态 service status",
                "打开本地搜索" => "打开搜索窗口 快捷键 Alt+F open search",
                "匹配路径" => "文件路径 目录 路徑 path folder",
                "单次结果上限" => "结果数量 限制 筆數 limit results",
                "自动启动内置 Everything" => "自启 随应用启动 autostart",
                "搜索分类" => "类别 分类规则 category categories",
                "录制目标" => "屏幕 范围 WGC capture target",
                "区域录制" => "选区 框选 region area",
                "录制显示器" => "全屏录制 屏幕 多屏 monitor display full screen",
                "录制窗口" => "窗口录制 应用程序 窗口选择 window",
                "帧率" => "FPS frame rate",
                "画质" => "质量 清晰度 码率 质量等级 quality bitrate",
                "系统声音" => "系统音频 电脑声音 桌面音频 loopback desktop audio",
                "系统音量" => "增益 混音 system volume gain mix",
                "麦克风" => "麦克风开关 话筒 microphone mic",
                "麦克风设备" => "话筒 输入设备 microphone input device",
                "麦克风音量" => "话筒 增益 混音 microphone volume gain mix",
                "鼠标高亮" => "指针 光标 cursor highlight",
                "倒计时" => "延时 延迟 countdown delay",
                "录制保存目录" | "保存位置" => "路径 输出目录 save folder path",
                "中断录制恢复" | "恢复中断录制" => "恢复素材 异常退出 recovery interrupted",
                "录制项目" | "最近录制" => "录制历史 素材 回放 project history",
                "内置播放器" => "播放 预览 回放 player preview",
                "剪辑与导出" => "裁剪 剪切 导出视频 MP4 WebM FFmpeg edit export",
                "系统音轨" | "麦克风音轨" => "独立音轨 分轨 混音 audio track",
                "标注文字" | "添加标注" | "删除标注" => "注释 文字标注 annotation",
                "分析空闲片段" => "静止片段 idle",
                _ => "",
            };
            add(Route(page, tab), Anchor::Field(name), keywords);
        }
        for (name, keywords) in [
            ("刷新", "refresh"),
            ("自动刷新", "auto refresh interval 间隔"),
            ("自定义区间", "日期 时间 custom date range"),
            ("覆盖状态", "数据来源 sources coverage"),
            ("用量热力图", "heatmap 热力"),
            ("最耗会话", "sessions top"),
            ("常用 Skills", "skills 技能"),
            ("工具调用", "tools"),
            ("每日明细", "daily table 每日 表格"),
            ("每日趋势", "trend 趋势"),
            ("趋势指标", "metric 指标"),
            ("模型单价", "price pricing 价格 费用"),
            ("聚合快照", "snapshot 快照"),
            ("导出 CSV", "export csv"),
            ("导出 JSON", "export json"),
            ("导入 JSON", "import json 快照"),
            ("开启统计", "enable 授权 consent 用量"),
            ("清除数据", "清除用量数据 清空统计 删除用量 清空用量 清除用量資料 clear usage delete usage"),
        ] {
            add(Route(9, 0), Anchor::Field(name), keywords);
        }
        entries.sort_by_key(|v| v.0);
        let mut seen = std::collections::HashSet::new();
        entries.into_iter().map(|(_, hit)| hit)
            .filter(|hit| seen.insert((hit.route, hit.anchor))).collect()
    }
}

struct Marker {
    start: Cell<Option<std::time::Instant>>,
    done: Cell<bool>,
    ready: async_channel::Sender<bool>,
}

/// One owner per view. Layout callbacks hold weak references so an older
/// result cannot scroll a new page or a replacement search hit.
pub(super) struct Highlight {
    label: &'static str,
    marker: Rc<Marker>,
    scroll: Option<gpui::ScrollHandle>,
    _expiry: gpui::Task<()>,
}

impl Highlight {
    pub(super) fn new<T: 'static>(
        label: &'static str,
        scroll: Option<&gpui::ScrollHandle>,
        cx: &mut Context<T>,
    ) -> Self {
        let (ready, rx) = async_channel::bounded::<bool>(1);
        let marker = Rc::new(Marker { start: Cell::new(None), done: Cell::new(false), ready });
        let weak = Rc::downgrade(&marker);
        let executor = cx.background_executor().clone();
        let expiry = cx.spawn(async move |owner, cx| {
            let Ok(reduced) = rx.recv().await else { return };
            executor.timer(Duration::from_millis(if reduced { 1800 } else { 1890 })).await;
            if !reduced {
                if owner.update(cx, |_, cx| cx.notify()).is_err() { return; }
                executor.timer(Duration::from_millis(120)).await;
            }
            if let Some(marker) = weak.upgrade() {
                marker.done.set(true);
                let _ = owner.update(cx, |_, cx| cx.notify());
            }
        });
        Self { label, marker, scroll: scroll.cloned(), _expiry: expiry }
    }

    pub(super) fn label(&self) -> &'static str { self.label }

    pub(super) fn matches(&self, labels: &[&str]) -> bool {
        !self.marker.done.get() && labels.contains(&self.label)
    }
}

/// The absolute canvas measures the whole row (not its first child), without
/// adding a border to layout or intercepting clicks. No frames during the hold.
pub(super) fn mark<D: gpui::Styled + gpui::ParentElement>(
    hit: Option<&Highlight>, labels: &[&str], row: D,
) -> D {
    let Some(hit) = hit.filter(|h| h.matches(labels)) else { return row };
    let marker = Rc::downgrade(&hit.marker);
    let live = marker.clone();
    let scroll = hit.scroll.clone();
    let ink = gpui::rgb(general::colors().link);
    let radius = general::edge(6.);
    row.relative().child(gpui::canvas(
        move |bounds, w, _| {
            if !marker.upgrade().is_some_and(|m| m.start.get().is_none()) { return; }
            w.on_next_frame(move |w, cx| {
                let Some(marker) = marker.upgrade() else { return };
                if marker.start.get().is_some() { return; }
                if let Some(scroll) = scroll {
                    let area = scroll.bounds();
                    let mut offset = scroll.offset();
                    offset.y += if bounds.size.height + px(24.) >= area.size.height {
                        area.origin.y + px(12.) - bounds.origin.y
                    } else {
                        area.center().y - bounds.center().y
                    };
                    scroll.set_offset(offset);
                }
                marker.start.set(Some(std::time::Instant::now()));
                let _ = marker.ready.try_send(cx.reduce_motion());
                w.refresh();
            });
        },
        move |bounds, _, w, cx| {
            let Some(marker) = live.upgrade().filter(|m| !m.done.get()) else { return };
            let Some(start) = marker.start.get() else { return };
            let ms = start.elapsed().as_secs_f32() * 1000.;
            let alpha = if cx.reduce_motion() {
                1.
            } else if ms < 90. && crate::motion::frame(w) {
                let t = ms / 90.;
                t * t * (3. - 2. * t)
            } else if ms >= 1890. {
                if ms < 2010. && crate::motion::frame(w) { (2010. - ms) / 120. } else { 0. }
            } else {
                1.
            };
            let fill = if crate::tones::high_contrast() { 0. } else { 0.08 };
            w.paint_quad(gpui::quad(bounds, radius, ink.alpha(alpha * fill),
                px(2.), ink.alpha(alpha), Default::default()));
        },
    ).absolute().top_0().left_0().size_full())
}

impl Home {
    pub(super) fn settings_scroll(&self) -> Option<&gpui::ScrollHandle> {
        match self.page {
            0 => self.quick_scroll.get(self.tab),
            1 => self.prompts.as_ref().map(|p| &p.scroll),
            2 => Some(&self.clipboard_scroll),
            3 => self.capture_scroll.get(self.tab),
            4 => Some(&self.extra_scroll[0]),
            5 => Some(&self.extra_scroll[1]),
            STARTUP_PAGE => Some(&self.extra_scroll[2]),
            PROXY_PAGE => Some(&self.extra_scroll[3]),
            DIAGNOSTICS_PAGE => Some(&self.extra_scroll[4]),
            7 => Some(&self.general.scroll),
            8 => Some(&self.system.scroll),
            9 => Some(&self.usage_scroll),
            10 => Some(&self.local_search_scroll),
            11 => Some(&self.video_scroll),
            _ => None,
        }
    }

    pub(super) fn open_hit(
        &mut self,
        page: usize,
        tab: usize,
        name: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = match page {
            0 if name == Route(0, 0).label() => self.quick_tab,
            _ => tab,
        };
        // A search result must not silently cancel a running video export.
        if self.page == 11 && page != 11 && self.video_page.as_ref().is_some_and(|p| p.read(cx).exporting()) {
            self.message = Some("请等待导出完成或先取消导出");
            w.focus(&self.focus, cx);
            cx.notify();
            return;
        }
        self.navigate(page, tab, w, cx);
        if page == 4 && !matches!(name, "启用翻译" | "启用 AI" | "模型与翻译") {
            if let Some(models) = &self.models {
                let scroll = self.extra_scroll[0].clone();
                self.message = models.update(cx, |m, cx| m.locate(name, &scroll, w, cx));
            }
            return;
        }
        if page == 6 {
            if let Some(gallery) = &self.shots {
                gallery.update(cx, |gallery, cx| gallery.locate(name, w, cx));
            }
            return;
        }
        if page == 9 {
            if let Some(usage) = &self.usage {
                if !usage.read(cx).enabled() && !matches!(name, "开启统计" | "用量统计" | "数据来源与统计设置" | "刷新" | "覆盖状态") {
                    self.message = Some("统计未开启，开启后可使用此功能。");
                }
                usage.update(cx, |usage, cx| usage.focus_hit(name, w, cx));
            }
            return;
        }
        if page == 10 {
            if let Some(settings) = &self.local_search {
                settings.update(cx, |settings, cx| settings.focus_hit(name, w, cx));
            }
            return;
        }
        if page == 11 {
            if let Some(page) = &self.video_page {
                self.message = page.update(cx, |page, cx| page.focus_hit(name, w, cx));
            }
            return;
        }
        let Some(scroll) = self.settings_scroll() else { return };
        if name == Route(page, tab).label() {
            scroll.set_offset(gpui::point(px(0.), px(0.)));
            return;
        }
        if page == 5 && let Some(about) = &self.about {
            w.focus(&about.read(cx).source.focus_handle(cx), cx);
        }
        // The installed engine determines which OCR rows actually exist.
        // Wait for their layout before focusing a field or starting the timer.
        if page == 3
            && tab == 1
            && self.general.ocr_enabled()
            && matches!(self.capture_form.ocr.engine, ocr::Engine::Checking)
        {
            self.capture_form.ocr.pending_hit = Some(name);
            return;
        }
        self.highlight_hit(page, tab, name, w, cx);
    }

    pub(super) fn highlight_hit(
        &mut self,
        page: usize,
        tab: usize,
        name: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if page == 0 {
            if tab != 0 && name == TABS[tab] {
                w.focus(&self.quick_focus[tab], cx);
                return;
            }
            if tab == SHORTCUTS_TAB
                && let Some((_, (cmd, _, _, _))) = quick_commands().find(|(_, row)| row.1 == name)
                && let Some(i) = KEY_COMMANDS.iter().position(|&key| key == cmd)
            {
                w.focus(&self.key_focus[i], cx);
            }
        }
        let label = match (page, name) {
            (1, "跳转 · 打开链接") => "跳转",
            (3, "识别模型") if !self.general.ocr_enabled() => "运行状态",
            (3, "文字方向检测" | "启动时预热 OCR" | "最低置信度")
                if !self.general.ocr_enabled()
                    || !matches!(self.capture_form.ocr.engine, ocr::Engine::Paddle(_)) =>
            {
                "运行状态"
            }
            (_, name) => name,
        };
        let field = match (page, label) {
            (1, "翻译提示词") => self.prompts.as_ref().map(|p| &p.translate),
            (1, "解释提示词") => self.prompts.as_ref().map(|p| &p.explain),
            (2, _) => self.clips.input_for(label),
            (3, "截图选区遮罩") => Some(&self.mask),
            (3, "截图导出目录") => Some(&self.folders[Folder::Export as usize].path),
            (3, "截图历史存储目录") => Some(&self.folders[Folder::History as usize].path),
            (3, "历史数量上限") => Some(&self.shot_limit),
            (3, "最低置信度") => Some(&self.capture_form.ocr.confidence),
            (3, _) => self.capture_form.input_for(label),
            (7, _) => self.general.skin_field(label),
            (8, "备份密码") => self.archive_field(),
            (PROXY_PAGE, _) => self.system.bridge_field(label),
            _ => None,
        };
        if let Some(input) = field {
            w.focus(&input.focus_handle(cx), cx);
        }
        self.highlight = Some(Highlight::new(label, self.settings_scroll(), cx));
        cx.notify();
    }

    pub(super) fn spot(&self, label: &str, row: Div) -> Div {
        mark(self.highlight.as_ref(), &[label], row)
    }
}
