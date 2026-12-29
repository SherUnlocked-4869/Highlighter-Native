//! A search hit identifies an existing control. Never activate it when
//! navigating to it, including the two clipboard deletion controls.
use super::*;
use std::{cell::Cell, time::Duration};

pub(super) const RESULT_PAGE: usize = 12;
pub(super) const ROW_HEIGHT: f32 = 34.;

const PROXY_TERMS: &str = "翻译服务 代理 Index-Translate proxy";
const ARCHIVE_TERMS: &str = "备份 恢复 加密 密码 備份 還原 密碼 password archive backup encrypted hnbackup";
const OCR_TERMS: &str = "文本识别 文字识别 PaddleOCR v4 简体中文 英文 Windows OCR 语言包 回退 fallback language pack";

// Keep each field's search aliases with its route. Repeated labels such as
// “运行状态” have different meanings per page. Row order breaks score ties.
const FIELDS: &[(usize, usize, &str, &str)] = &[
    (0, 1, "桌面工具", "其它 其他 other"),
    (0, FAVORITES_TAB, "常用", "编辑常用 启动时显示常用 收藏 pinned favorites"),
    (5, 0, "更新源地址", ""),
    (
        1,
        0,
        "启用自动划词",
        "启用划词工具栏 自动划词 按应用暂停自动划词 恢复自动划词 托盘 pause automatic selection per app",
    ),
    (1, 0, "剪贴板兼容模式", ""),
    (1, 0, "仅手动划词的应用", "应用排除 划词排除 手动名单 关闭自动划词 应用路径 例外程序 僅手動劃詞 manual selection exclusions exe"),
    (
        1,
        0,
        "Winc 划词识字",
        "PaddleOCR Windows OCR 编辑器 高亮 选词",
    ),
    (1, 0, "搜索引擎", "Bing 百度 Google"),
    (1, 0, "内置功能设置", ""),
    (1, 0, "保存划词工具设置", ""),
    (1, 0, "功能与顺序", ""),
    (1, 0, "图片翻译", "划词 浮条 截图 选区 多模态"),
    (1, 0, "翻译提示词", ""),
    (1, 0, "解释提示词", ""),
    (1, 0, "图片翻译提示词", "多模态 Image translation"),
    (1, 0, "翻译原语言", "语言方向 自动检测"),
    (1, 0, "翻译目标语言", "语言方向 自动检测"),
    (1, 0, "翻译思考强度", ""),
    (1, 0, "解释思考强度", ""),
    (1, 0, "划词追问", ""),
    (1, 0, "追问轮数", ""),
    (1, 0, "保存对话到本地", ""),
    (1, 0, "自定义 AI 功能", ""),
    (1, 0, "跳转 · 打开链接", ""),
    (1, 0, "单行复制", ""),
    (1, 0, "查历史", ""),
    (1, 0, "收录", ""),
    (2, 0, "启用剪贴板历史", ""),
    (2, 0, "暂停记录", ""),
    (2, 0, "保存剪贴板设置", ""),
    (2, 0, "记录文本与链接", "记录文本和链接"),
    (2, 0, "记录静态图片", "记录图片"),
    (2, 0, "记录复制的文件（仅保存路径）", "记录文件"),
    (2, 0, "普通记录数量上限", ""),
    (2, 0, "普通记录保留天数", ""),
    (2, 0, "容量与保留", ""),
    (2, 0, "排除应用", "隐私 忽略应用"),
    (2, 0, "打开剪贴板历史", "打开历史面板 刷新"),
    (2, 0, "清空普通记录", ""),
    (2, 0, "清空全部记录（含置顶）", ""),
    (3, 0, "截图导出目录", "保存目录 save directory"),
    (3, 0, "截图历史存储目录", "历史目录 保存路径 history directory"),
    (3, 0, "文件命名模板", "文件名 name template"),
    (3, 0, "序号跨截图保留", ""),
    (3, 0, "水印文字", "watermark"),
    (3, 0, "水印不透明度", "watermark"),
    (3, 0, "水印附加日期", "watermark"),
    (3, 0, "一键隐私涂抹", "OCR 马赛克 打码 隐私信息 自动遮挡 隱私資訊 馬賽克 redact mosaic privacy"),
    (3, 0, "中国大陆手机号", "隐私涂抹 手机号码 +86 privacy"),
    (3, 0, "中国大陆身份证号", "隐私涂抹 身份证号码 身分證 privacy"),
    (3, 0, "API 密钥与令牌", "隐私涂抹 API Key apikey bearer token privacy"),
    (3, 0, "电子邮箱", "隐私涂抹 邮件地址 邮箱地址 email privacy"),
    (3, 0, "银行卡号", "隐私涂抹 信用卡 Luhn privacy"),
    (3, 0, "IPv4 地址", "隐私涂抹 IP 地址 privacy"),
    (3, 0, "截图选区遮罩", ""),
    (3, 0, "双击复制截图", ""),
    (3, 0, "截图快门音", "声音 音效 静音 快门 shutter"),
    (3, 0, "截图带光标", "鼠标 指针 光标 cursor"),
    (3, 0, "截图时隐藏主界面", "截图时包含主界面"),
    (3, 0, "精简截图工具栏", "常用直达 完整栏 简化 更多 工具栏 固定工具 固定到首栏 釘選工具 simple toolbar compact pinned tools"),
    (3, 0, "截图工具栏显示取色", ""),
    (3, 0, "复制后自动保存", ""),
    (3, 0, "保存时使用导出目录", "快速保存到截图导出目录 一键快速保存"),
    (3, 0, "长截图默认方向", ""),
    (3, 0, "记录截图历史", ""),
    (3, 0, "历史数量上限", ""),
    (3, 1, "识别模型", OCR_TERMS),
    (3, 1, "运行状态", OCR_TERMS),
    (3, 1, "文字方向检测", "文本识别 文字识别 OCR PaddleOCR 角度 旋转 方向偵測 orientation angle rotation"),
    (3, 1, "启动时预热 OCR", "文本识别 文字识别 PaddleOCR 热启动 熱啟動 预热 預熱 hot start preload warmup"),
    (3, 1, "最低置信度", "文本识别 文字识别 OCR PaddleOCR 最小置信度 信賴度 阈值 過濾 confidence threshold"),
    (3, 1, "识别后操作", "截图 文本识别 OCR 复制全部文本 关闭截图"),
    (3, 2, "贴图滚轮缩放步进", "固定到屏幕 鼠标 zoom pin"),
    (3, 2, "滚轮调透明度", "贴图 Ctrl 鼠标 透明度 opacity"),
    (6, 0, "截图标签与搜索", ""),
    (6, 0, "批量导出和删除截图", ""),
    (6, 0, "导出 PDF", ""),
    (6, 0, "双图对比", "截图对比 版本 并排 比较 compare side by side"),
    (6, 0, "识别图中文字", "OCR 索引"),
    (2, 0, "隐藏后释放面板", ""),
    (2, 0, "原件容量上限", ""),
    (2, 0, "磁盘软上限", ""),
    (2, 0, "缩略图容量上限", ""),
    (4, 0, "支持图像输入", ""),
    (4, 0, "供应商与 API 密钥", ""),
    (4, 0, "添加供应商", ""),
    (4, 0, "API 地址", ""),
    (4, 0, "API 协议", ""),
    (4, 0, "自定义请求头", ""),
    (4, 0, "模型目录", "添加模型 获取可用模型 add model fetch models 新增模型"),
    (4, 0, "模型 ID", ""),
    (4, 0, "上下文长度", ""),
    (4, 0, "最大输出", ""),
    (4, 0, "支持思考模型", ""),
    (4, 0, "支持的思考档位", "思考强度 推理档位 reasoning effort 思考強度"),
    (4, 0, "请求超时", ""),
    (4, 0, "请求路径", ""),
    (4, 0, "模型列表路径", ""),
    (4, 0, "保存供应商配置", ""),
    (4, 1, "功能模型", "图片翻译 多模态 bilibili Index-Translate Image translation"),
    (7, 0, "主题", "外观 深色 浅色 跟随系统 外觀 淺色 跟隨系統 appearance dark light system"),
    (7, 0, "主色", "外观"),
    (7, 0, "圆角", "外观"),
    (7, 0, "紧凑布局", "外观"),
    (7, 0, "减少动态效果", "动画 减少动效 过渡 无障碍 reduce motion animation"),
    (7, 0, "皮肤图片路径", "外观 背景 壁纸 图片 不透明度 skin"),
    (7, 0, "皮肤透明度", "外观 背景 壁纸 图片 不透明度 skin"),
    (7, 0, "自定义 CSS", "外观 皮肤 样式 配色 css"),
    (7, 0, "界面语言", "简体中文 繁体中文 簡體中文 繁體中文 英文 英語 中文 English language locale Chinese simplified traditional zh-CN zh-TW en-US 介面語言"),
    (7, 0, "界面缩放", "自动 系统 DPI 缩放 scale scaling"),
    (STARTUP_PAGE, 0, "开机自动启动", "启动与托盘 开机自启 登录"),
    (STARTUP_PAGE, 0, "启用系统托盘", ""),
    (STARTUP_PAGE, 0, "单击立即截图", "托盘 快截 双击"),
    (STARTUP_PAGE, 0, "游戏模式", ""),
    (DIAGNOSTICS_PAGE, 0, "运行日志", ""),
    (3, 1, "启用文字识别", "通用 功能模块 插件 文本识别 OCR general modules"),
    (4, 0, "启用翻译", "通用 功能模块 插件 general modules"),
    (4, 0, "启用 AI", "通用 功能模块 插件 general modules"),
    (8, 0, "软件数据目录", ""),
    (PROXY_PAGE, 0, "代理状态", PROXY_TERMS),
    (PROXY_PAGE, 0, "随 Highlighter 启动", PROXY_TERMS),
    (PROXY_PAGE, 0, "端口", PROXY_TERMS),
    (PROXY_PAGE, 0, "监听地址", PROXY_TERMS),
    (PROXY_PAGE, 0, "上游 API 地址", PROXY_TERMS),
    (PROXY_PAGE, 0, "沉浸式翻译配置", PROXY_TERMS),
    (8, 0, "备份模块", "本地备份与恢复 剪贴板 截图 对话 设置"),
    (8, 0, "单文件加密备份", ARCHIVE_TERMS),
    (8, 0, "备份密码", ARCHIVE_TERMS),
    (8, 0, "导出单文件", ARCHIVE_TERMS),
    (8, 0, "导入单文件", ARCHIVE_TERMS),
    (8, 0, "备份目标目录", ""),
    (8, 0, "备份来源目录", "删除未完成备份 清理中断 备份恢复目录"),
    (8, 0, "外部截图历史目录", ""),
    (8, 0, "创建目录备份", "创建备份 建立備份 本地备份 导出 backup"),
    (8, 0, "预览备份", "检查备份 校验"),
    (8, 0, "恢复备份", "还原 导入 restore"),
    (DIAGNOSTICS_PAGE, 0, "预览诊断信息", ""),
    (DIAGNOSTICS_PAGE, 0, "导出诊断包", "本地诊断 ZIP"),
    (8, 0, "管理截图历史", "清空截图历史 历史管理 管理截圖歷史 manage capture history"),
    (6, 0, "空间管理", "空间占用 容量提醒 清理 截图 history cleanup capacity"),
    (6, 0, "清空截图历史", "清除截图历史 系统与数据 系统数据 clear history"),
    (DIAGNOSTICS_PAGE, 0, "恢复默认设置", ""),
    (10, 0, "运行状态", "服务 连接 状态 服务状态 service status"),
    (10, 0, "打开本地搜索", "打开搜索窗口 快捷键 Alt+F open search"),
    (10, 0, "匹配路径", "文件路径 目录 路徑 path folder"),
    (10, 0, "单次结果上限", "结果数量 限制 筆數 limit results"),
    (10, 0, "自动启动内置 Everything", "自启 随应用启动 autostart"),
    (10, 0, "搜索分类", "类别 分类规则 分类排序 拖动 上移 下移 順序 拖曳 category categories reorder drag"),
    (11, 0, "当前状态", ""),
    (11, 0, "录制目标", "屏幕 范围 WGC capture target"),
    (11, 0, "区域录制", "选区 框选 region area"),
    (11, 0, "录制显示器", "全屏录制 屏幕 多屏 monitor display full screen"),
    (11, 0, "录制窗口", "窗口录制 应用程序 窗口选择 window"),
    (11, 0, "帧率", "FPS frame rate"),
    (11, 0, "画质", "质量 清晰度 码率 质量等级 quality bitrate"),
    (11, 0, "系统声音", "系统音频 电脑声音 桌面音频 loopback desktop audio"),
    (11, 0, "仅录目标应用声音", "播放声音 应用音量 进程录音 窗口声音 application audio process loopback"),
    (11, 0, "系统音量", "增益 混音 system volume gain mix"),
    (11, 0, "麦克风", "麦克风开关 话筒 microphone mic"),
    (11, 0, "麦克风设备", "话筒 输入设备 microphone input device"),
    (11, 0, "麦克风音量", "话筒 增益 混音 microphone volume gain mix"),
    (11, 0, "鼠标高亮", "指针 光标 cursor highlight"),
    (11, 0, "倒计时", "延时 延迟 countdown delay"),
    (11, 0, "保存位置", "路径 输出目录 save folder path"),
    (11, 0, "录制保存目录", "路径 输出目录 save folder path"),
    (11, 0, "选择录制保存目录", ""),
    (11, 0, "恢复默认目录", ""),
    (11, 0, "开始录制", ""),
    (11, 0, "开始区域录制", ""),
    (11, 0, "停止录制", ""),
    (11, 0, "打开保存目录", ""),
    (11, 0, "中断录制恢复", "恢复素材 异常退出 recovery interrupted"),
    (11, 0, "恢复中断录制", "恢复素材 异常退出 recovery interrupted"),
    (11, 0, "录制项目", "录制历史 素材 回放 project history"),
    (11, 0, "内置播放器", "播放 预览 回放 player preview"),
    (
        11,
        0,
        "整理图文步骤",
        "录屏标记 截图 操作步骤 导出 Markdown PNG marker illustrated instructions",
    ),
    (
        11,
        0,
        "剪辑与导出",
        "裁剪 剪切 导出视频 MP4 WebM FFmpeg edit export",
    ),
    (11, 0, "系统音轨", "独立音轨 分轨 混音 audio track"),
    (11, 0, "应用音轨", "独立音轨 分轨 应用声音 application audio track"),
    (11, 0, "麦克风音轨", "独立音轨 分轨 混音 audio track"),
    (11, 0, "标注文字", "注释 文字标注 annotation"),
    (11, 0, "添加标注", "注释 文字标注 annotation"),
    (11, 0, "删除标注", "注释 文字标注 annotation"),
    (11, 0, "分析空闲片段", "静止片段 idle"),
    (11, 0, "最近录制", "录制历史 素材 回放 project history"),
    (9, 0, "刷新", "refresh"),
    (9, 0, "自动刷新", "auto refresh interval 间隔"),
    (9, 0, "自定义区间", "日期 时间 custom date range"),
    (9, 0, "覆盖状态", "数据来源 sources coverage"),
    (9, 0, "用量热力图", "heatmap 热力"),
    (9, 0, "最耗会话", "sessions top"),
    (9, 0, "常用 Skills", "skills 技能"),
    (9, 0, "工具调用", "tools"),
    (9, 0, "每日明细", "daily table 每日 表格"),
    (9, 0, "每日趋势", "trend 趋势"),
    (9, 0, "趋势指标", "metric 指标"),
    (9, 0, "模型单价", "price pricing 价格 费用"),
    (9, 0, "聚合快照", "snapshot 快照"),
    (9, 0, "导出 CSV", "export csv"),
    (9, 0, "导出 JSON", "export json"),
    (9, 0, "导入 JSON", "import json 快照"),
    (9, 0, "开启统计", "enable 授权 consent 用量"),
    (9, 0, "清除数据", "清除用量数据 清空统计 删除用量 清空用量 清除用量資料 clear usage delete usage"),
];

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
fn command_route(id: usize, group: usize, edit: bool) -> Route {
    if edit {
        Route(0, SHORTCUTS_TAB)
    } else if id == TOGGLE_PROXY {
        Route(PROXY_PAGE, 0)
    } else {
        Route(0, group)
    }
}

impl Hit {
    pub(super) fn target(self) -> &'static str {
        match self.anchor {
            Anchor::Link { target, .. } => target,
            Anchor::Command(TOGGLE_PROXY) if self.route == Route(PROXY_PAGE, 0) => "代理状态",
            _ => self.caption,
        }
    }

    pub(super) fn action(self) -> Option<&'static str> {
        matches!(self.anchor, Anchor::Command(_))
            .then_some(if self.route.1 == SHORTCUTS_TAB { "改键" } else { "定位" })
    }

    pub(super) fn alternate(self) -> Option<Self> {
        let Anchor::Command(id) = self.anchor else { return None };
        let (group, _) = quick_commands().find(|(_, row)| row.0 == id)?;
        if group == SHORTCUTS_TAB { return None; }
        let edit = self.route != Route(0, SHORTCUTS_TAB);
        Some(Self { route: command_route(id, group, edit), ..self })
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

// Contextual tools live inside a page, an editor or a second window. Match
// a whole phrase on its existing entry point only. Putting these in the route
// aliases would match every control on that page, even for "file" or "JSON".
fn feature_terms(route: Route, anchor: Anchor, tokens: &[&str]) -> &'static str {
    let phrases: &[&'static str] = match (route, anchor) {
        (Route(6, 0), Anchor::Page) => &[
            "拼图",
            "拼成一张",
            "截图拼图",
            "拼圖",
            "拼成一張",
            "contact sheet",
            "combine images",
            "image collage",
            "相关待办",
            "相關待辦",
            "linked tasks",
            "图例",
            "图例追踪",
            "圖例",
            "圖例追蹤",
            "按颜色看",
            "按顏色看",
            "灰度预览",
            "灰階預覽",
            "legend",
            "chart legend",
            "inspect colors",
            "grayscale preview",
        ],
        (Route(6, 0), Anchor::Field("导出 PDF")) => &[
            "按宽分页",
            "按寬分頁",
            "长图分页",
            "長圖分頁",
            "长图 pdf",
            "长图pdf",
            "fit width across pages",
            "multipage pdf",
        ],
        (Route(6, 0), Anchor::Field("识别图中文字")) => &[
            "识字复查",
            "识别范围",
            "辨識範圍",
            "文字截断",
            "文字截斷",
            "ocr review",
            "ocr scope",
            "recognition scope",
        ],
        (Route(10, 0), Anchor::Field("打开本地搜索")) => &[
            "文件篮",
            "文件籃",
            "暂存列表",
            "暂存文件",
            "暫存檔案",
            "file basket",
            "staged files",
            "附件重名",
            "文件重名",
            "检查名称",
            "檢查名稱",
            "试填名称",
            "試填名稱",
            "duplicate filenames",
            "check names",
            "filename check",
            "json 预览",
            "json预览",
            "json 預覽",
            "json預覽",
            "json preview",
            "预览内查找",
            "在预览中查找",
            "在預覽中尋找",
            "find in preview",
        ],
        (Route(11, 0), Anchor::Field("整理图文步骤")) => &[
            "标记间隔",
            "標記間隔",
            "章节时间",
            "章節時間",
            "复制章节时间",
            "複製章節時間",
            "marker interval",
            "marker intervals",
            "chapter times",
            "chapter timestamps",
        ],
        (Route(11, 0), Anchor::Field("分析空闲片段")) => &[
            "停顿分析",
            "停頓分析",
            "空闲检测",
            "空閒片段",
            "idle segments",
            "detect pauses",
            "只找无声且静止",
            "只找無聲且靜止",
            "试听切口",
            "試聽切口",
            "silent and still",
            "preview cut",
        ],
        (Route(TODO_PAGE, 0), Anchor::Page) => &[
            "重复试算",
            "重複試算",
            "刷新试算",
            "下次重复",
            "repeat preview",
            "next occurrence",
            "核对时间",
            "核對時間",
            "时间依据",
            "時間依據",
            "check time",
            "time evidence",
        ],
        (Route(2, 0), Anchor::Field("打开剪贴板历史")) => &[
            "比较文本",
            "比較文字",
            "文本对比",
            "显示空白",
            "compare text",
            "text diff",
            "换成本地时间",
            "換成本地時間",
            "时间换算",
            "unix 时间戳",
            "unix时间戳",
            "convert to local time",
            "unix timestamp",
        ],
        (Route(0, SHORTCUTS_TAB), Anchor::Page) => &[
            "快捷键冲突",
            "快捷键诊断",
            "快速鍵衝突",
            "shortcut issues",
            "hotkey conflicts",
        ],
        (_, Anchor::Command(CAPTURE)) => &[
            "量间距",
            "量間距",
            "像素距离",
            "颜色对比度",
            "比較兩點",
            "比较两点",
            "measure distance",
            "pixel distance",
            "color contrast",
        ],
        (_, Anchor::Command(REGION_TABLE)) => &[
            "行列跟读",
            "行欄跟讀",
            "表格跟读",
            "合并核对",
            "合并单元格",
            "查本列空值重号",
            "查本欄空值重號",
            "merged cells",
            "check unique",
            "row highlight",
            "table crosshair",
        ],
        (_, Anchor::Command(REGION_QR)) => &[
            "同图多码",
            "多码识别",
            "多碼辨識",
            "多个二维码",
            "multiple qr codes",
        ],
        _ => return "",
    };
    // Prefer "chart legend" to its independently useful suffix "legend".
    phrases
        .iter()
        .copied()
        .filter(|phrase| {
            phrase
                .split_ascii_whitespace()
                .all(|part| tokens.contains(&part))
        })
        .max_by_key(|phrase| phrase.len())
        .unwrap_or("")
}

// Whole tokens only, bound to catalog entries. No fuzzy initials on paths,
// user content or localized strings, and no expansion of individual letters.
fn initials(anchor: Anchor, name: &str) -> &'static str {
    if let Anchor::Command(id) = anchor {
        return match id {
            CAPTURE => "qyjt jt",
            REGION_FULL => "jqqp qpjt",
            REGION_FOCUS => "jqjdck ckjt",
            REGION_DELAY => "ycjt",
            REGION_LONG => "cjt gdjt",
            REGION_PIN => "jttt",
            REGION_TABLE => "bgsb jtbgsb",
            REGION_OCR => "jtsz jtwzsb",
            REGION_TRANSLATE => "jtfy",
            REGION_IMAGE_TRANSLATE => "tpfy",
            REGION_QR => "ewm sm",
            REGION_COPY => "jtbfz",
            REGION_FAST => "jtbksbc ksbc",
            REGION_SAVE_AS => "jtblcw lcw",
            CLIPBOARD => "jtb jtbls dkjtbls",
            OPEN_GALLERY => "jtls dkjtls",
            TODO_QUICK => "kjdb xjdb",
            PIN_LOCAL => "bdtt tcbdtp",
            LOCAL_SEARCH => "bdss wjss dkbdss",
            RECORD_TOGGLE => "kslz tzlz",
            RECORD_TOGGLE_PAUSE => "ztlz jxlz",
            EXIT_THROUGH => "tcct",
            TOGGLE_PROXY => "fydl",
            _ => "",
        };
    }
    match name {
        "快捷操作" => "kjcz",
        "待办清单" => "db dbqd",
        "截图历史" => "jtls",
        "录屏" => "lp splz",
        "设备电量" => "sbdl wsdl",
        "用量统计" => "yltj",
        "用量设置" => "ylsz",
        "外观与语言" => "wgyyy wgyy",
        "启动与托盘" => "tp qdytp",
        "快捷键" => "kjj",
        "截图与保存" => "jtybc jtbc",
        "贴图" => "tt",
        "文字识别" => "wzsb",
        "录屏参数" => "lpcs lzcs",
        "划词工具" => "hcgj",
        "剪贴板" => "jtb",
        "本地搜索" => "bdss wjss",
        "模型与翻译" => "mxyfy mxfy",
        "翻译代理" => "fydl",
        "数据与备份" => "sjybf sjbf",
        "诊断与重置" => "zdycz",
        "关于与更新" => "gyygx gygx",
        "启用自动划词" => "zdhc",
        "精简截图工具栏" => "jjjtgjl jtgjl",
        "双图对比" => "stdb",
        "界面缩放" => "jmsf",
        "游戏模式" => "yxms",
        "录制保存目录" => "lzbcml",
        _ => "",
    }
}

impl Home {
    pub(super) fn refresh_hits(&mut self, preserve_selection: bool) {
        let previous = self.hits.get(self.active).copied().filter(|_| preserve_selection);
        self.hits = if self.search_query.is_empty() {
            Vec::new()
        } else {
            Self::search_catalog(&self.search_query, &self.keys, &self.key_labels)
        };
        if let Some(hit) = previous
            && let Some(i) = self.hits.iter().position(|v| v.route == hit.route && v.anchor == hit.anchor)
        {
            if self.active != i {
                self.select_hit(i);
            }
            return;
        }
        self.active = 0;
        self.result_limit = RESULT_PAGE;
        self.results_scroll.set_offset(gpui::point(px(0.), px(0.)));
    }

    pub(super) fn select_hit(&mut self, index: usize) {
        if index >= self.result_limit {
            self.result_limit = self.hits.len();
        }
        self.active = index;
        self.results_scroll.scroll_to_item(index);
    }

    fn search_catalog(
        query: &str, keys: &[usize; KEY_COMMANDS.len()],
        labels: &[gpui::SharedString; KEY_COMMANDS.len()],
    ) -> Vec<Hit> {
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
            let feature = feature_terms(route, anchor, &tokens);
            let sources = [caption.as_str(), description.as_str(), path.as_str(), feature];
            let aliases = initials(anchor, name);
            let mut abbreviation = false;
            let score: Option<usize> = tokens.iter().map(|token| {
                sources.iter().enumerate().filter_map(|(index, source)| {
                    let offset = source.find(*token)?;
                    Some(index * 1000 + source[..offset].encode_utf16().count())
                }).min().or_else(|| {
                    if !aliases.split_ascii_whitespace().any(|a| a == *token) { return None; }
                    abbreviation = true;
                    Some(0)
                })
            }).sum();
            if let Some(score) = score {
                let tier = if query == name.to_lowercase() || query == tr(name).to_lowercase() {
                    0
                } else if matches!(anchor, Anchor::Command(cmd) if query == old_action_name(cmd).to_lowercase()) {
                    1
                } else if abbreviation { 4 } else if score < 1000 { 2 } else { 3 };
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
        let edit_query = ["改键", "改鍵", "快捷键", "热键", "快速鍵", "快捷鍵", "熱鍵",
            "shortcut", "hotkey", "rebind"].iter().any(|term| query.contains(term));
        let bindings = format!("{} {} {} 快速鍵 快捷鍵 热键 熱鍵 hotkeys shortcuts rebind",
            terms("设置"), terms("快捷键"), terms("改键"));
        let tabs = TABS.map(terms);
        for (group, (cmd, _, desc, _)) in quick_commands() {
            let state_labels = match cmd {
                RECORD_TOGGLE => ["开始全屏录制", "取消录制", "停止录制"],
                RECORD_TOGGLE_PAUSE => ["暂停录制", "继续录制", ""],
                TOGGLE_PROXY => ["启动翻译代理", "停止翻译代理", ""],
                PIN_LOCAL => ["固定图片到屏幕", "", ""],
                CLIPBOARD => ["时间筛选", "来源筛选", "近 7 天"],
                REGION_LONG => ["撤回上一段", "接缝", ""],
                REGION_OCR => ["OCR", "文字识别", "识别图中文字"],
                REGION_TABLE => ["本地表格预览", "TSV", "XLSX 导出选区 导出整个 匯出選取範圍 export selection"],
                _ => ["", "", ""],
            };
            let detail = format!("{} {} {} {}", terms(desc), terms(old_action_name(cmd)),
                state_labels.map(terms).join(" "),
                if matches!(cmd, REGION_FAST | REGION_SAVE_AS) { "其它 其他 other" } else { "" });
            let chord: &str = KEY_COMMANDS.iter()
                .position(|&key| key == cmd)
                .filter(|&i| keys[i] as u32 != 0)
                .map(|i| labels[i].as_ref())
                .unwrap_or("");
            let edit = edit_query || (!chord.is_empty() && query.contains(&chord.to_lowercase()));
            add(command_route(cmd, group, edit), Anchor::Command(cmd),
                &format!("{detail} {chord} {} {bindings}", tabs[group]));
        }
        for &(page, tab, name, keywords) in FIELDS {
            add(Route(page, tab), Anchor::Field(name), keywords);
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
        if self.page != page {
            return;
        }
        // Ctrl+K and duplicate-key diagnostics can target a filtered-out row.
        if page == 0 && tab == SHORTCUTS_TAB {
            self.shortcut_issues = false;
        }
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
                if !usage.read(cx).enabled() && !matches!(name, "开启统计" | "用量统计" | "数据来源与统计设置" | "刷新" | "覆盖状态" | "清除数据") {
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
        if page == 5 && name == "更新源地址" && let Some(about) = &self.about {
            about.update(cx, |about, cx| about.expand_source(w, cx));
        }
        if page == 7 && name == "自定义 CSS" {
            self.expand_css(w, cx);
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
            (1, "图片翻译提示词") => self.prompts.as_ref().map(|p| &p.image_translate),
            (2, _) => self.clips.as_ref().and_then(|clips| clips.input_for(label)),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn hits(query: &str) -> Vec<Hit> {
        let mut keys = [0; KEY_COMMANDS.len()];
        let mut labels = std::array::from_fn(|_| gpui::SharedString::from("未设置"));
        let i = KEY_COMMANDS.iter().position(|&id| id == REGION_PIN).unwrap();
        keys[i] = 42;
        labels[i] = "Ctrl+Shift+F7".into();
        Home::search_catalog(&query.to_lowercase(), &keys, &labels)
    }

    #[test]
    fn contextual_features_locate_their_existing_page_or_control() {
        let gallery = Route(6, 0);
        let recording = Route(11, 0);
        let local = Route(10, 0);
        for (route, anchor, queries) in [
            (
                gallery,
                Anchor::Page,
                &[
                    "拼图",
                    "截图历史 拼图",
                    "拼成一張",
                    "相关待办",
                    "图例",
                    "图例追踪",
                    "contact sheet",
                    "linked tasks",
                    "chart legend",
                    "按颜色看",
                    "inspect colors",
                ][..],
            ),
            (
                gallery,
                Anchor::Field("导出 PDF"),
                &["按宽分页", "长图 PDF", "fit width across pages"],
            ),
            (
                gallery,
                Anchor::Field("识别图中文字"),
                &["识字复查", "OCR scope"],
            ),
            (
                local,
                Anchor::Field("打开本地搜索"),
                &[
                    "文件篮",
                    "附件重名",
                    "JSON 预览",
                    "JSON预览",
                    "本地搜索 JSON 预览",
                    "预览内查找",
                    "file basket",
                    "duplicate filenames",
                    "JSON preview",
                    "find in preview",
                ],
            ),
            (
                recording,
                Anchor::Field("整理图文步骤"),
                &[
                    "标记间隔",
                    "章节时间",
                    "复制章节时间",
                    "marker intervals",
                    "chapter times",
                ],
            ),
            (
                recording,
                Anchor::Field("分析空闲片段"),
                &[
                    "空闲片段",
                    "停顿分析",
                    "idle segments",
                    "试听切口",
                    "只找无声且静止",
                    "silent and still",
                ],
            ),
            (
                Route(TODO_PAGE, 0),
                Anchor::Page,
                &[
                    "重复试算",
                    "核对时间",
                    "時間依據",
                    "repeat preview",
                    "time evidence",
                ],
            ),
            (
                Route(2, 0),
                Anchor::Field("打开剪贴板历史"),
                &[
                    "比较文本",
                    "换成本地时间",
                    "Unix 时间戳",
                    "text diff",
                    "convert to local time",
                ],
            ),
            (
                Route(0, SHORTCUTS_TAB),
                Anchor::Page,
                &["快捷键冲突", "shortcut issues"],
            ),
        ] {
            for &query in queries {
                let rows = hits(query);
                assert!(
                    rows.first()
                        .is_some_and(|h| h.route == route && h.anchor == anchor),
                    "{query}: {:?}",
                    rows.first().map(|h| h.caption)
                );
                assert!(
                    rows[0].action().is_none() && rows[0].alternate().is_none(),
                    "{query}"
                );
            }
        }
    }

    #[test]
    fn feature_aliases_keep_short_queries_and_quick_action_routes_stable() {
        for (query, target) in [
            ("JSON", "导出 JSON"),
            ("文件", "文件命名模板"),
            ("预览", "预览备份"),
            ("间隔", "自动刷新"),
            ("快捷键", "快捷键"),
            ("录屏", "录屏"),
        ] {
            assert_eq!(
                hits(query).first().map(|h| h.target()),
                Some(target),
                "{query}"
            );
        }
        for query in ["file", "preview", "json", "预览", "basket", "附件"] {
            assert_eq!(
                feature_terms(Route(10, 0), Anchor::Field("打开本地搜索"), &[query]),
                ""
            );
        }
        for (query, command) in [
            ("量间距", CAPTURE),
            ("color contrast", CAPTURE),
            ("行列跟读", REGION_TABLE),
            ("merged cells", REGION_TABLE),
            ("查本列空值重号", REGION_TABLE),
            ("多个二维码", REGION_QR),
            ("multiple QR codes", REGION_QR),
        ] {
            let rows = hits(query);
            assert!(
                rows.first().is_some_and(|h| h.route == Route(0, 0)
                    && h.anchor == Anchor::Command(command)
                    && h.action() == Some("定位")),
                "{query}"
            );
            assert_eq!(rows.len(), 1, "{query}");
        }
        assert!(hits("截图历史 附件重名").is_empty());
    }

    #[test]
    fn all_commands_have_one_result_and_only_navigable_alternatives() {
        let mut seen = std::collections::HashSet::new();
        for (group, (id, name, _, _)) in quick_commands() {
            let rows: Vec<_> = hits(name).into_iter()
                .filter(|hit| hit.anchor == Anchor::Command(id)).collect();
            assert_eq!(rows.len(), 1, "{name}");
            assert!(seen.insert(id));
            let hit = rows[0];
            if id == TOGGLE_PROXY {
                assert!(hit.route == Route(PROXY_PAGE, 0));
                assert_eq!(hit.target(), "代理状态");
            } else {
                assert!(hit.route == Route(0, group), "{name}");
            }
            if id == SELECTION_KEY {
                assert!(hit.alternate().is_none());
                assert_eq!(hit.action(), Some("改键"));
            } else {
                let alternate = hit.alternate().unwrap();
                assert!(alternate.route == Route(0, SHORTCUTS_TAB));
                assert_eq!(alternate.target(), name);
                assert!(alternate.alternate().unwrap().route == hit.route);
                assert_eq!(hit.action(), Some("定位"));
            }
        }
        assert_eq!(seen.len(), KEY_COMMANDS.len());
    }

    #[test]
    fn initials_are_whole_catalog_tokens_with_stable_destinations() {
        for (query, label) in [
            ("jtls", "截图历史"), ("JTB", "剪贴板"), ("hcgj", "划词工具"),
            ("sbdl", "设备电量"), ("jjjtgjl", "精简截图工具栏"),
            ("bdss", "本地搜索"), ("jtls 历史", "截图历史"),
            ("dbqd", "待办清单"),
        ] {
            let rows = hits(query);
            assert_eq!(rows.first().map(|v| v.caption), Some(label), "{query}");
            assert!(rows[0].alternate().is_none());
        }
        assert!(hits("jtl").iter().all(|h| h.caption != "截图历史"));
        assert!(hits("kjdb").iter().any(|h| h.anchor == Anchor::Command(TODO_QUICK)));
        let matches: Vec<_> = hits("jtb 快捷键").into_iter()
            .filter(|h| h.anchor == Anchor::Command(CLIPBOARD)).collect();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].route.1, SHORTCUTS_TAB);
        assert_ne!(matches[0].alternate().unwrap().route.1, SHORTCUTS_TAB);
        assert_eq!(hits("截图历史")[0].caption, "截图历史");
        assert!(hits("OCR").iter().any(|v| v.anchor == Anchor::Command(REGION_OCR)));
        assert!(hits("Ctrl+Shift+F7")[0].anchor == Anchor::Command(REGION_PIN));
        assert!(hits("导出选区").iter().any(|v| v.anchor == Anchor::Command(REGION_TABLE)));
    }

    #[test]
    fn legacy_and_new_workflow_terms_locate_existing_actions() {
        for (query, id) in [
            ("固定图片到屏幕", PIN_LOCAL),
            ("固定本地图片", PIN_LOCAL),
            ("时间筛选", CLIPBOARD),
            ("撤回上一段", REGION_LONG),
            ("tsv", REGION_TABLE),
        ] {
            assert!(
                hits(query).iter().any(|h| h.anchor == Anchor::Command(id)),
                "{query}"
            );
        }
        for (query, route, field) in [
            ("通用 功能模块 启用文字识别", Route(3, 1), "启用文字识别"),
            ("常用直达", Route(3, 0), "精简截图工具栏"),
            ("完整栏", Route(3, 0), "精简截图工具栏"),
            ("按应用暂停自动划词", Route(1, 0), "启用自动划词"),
            ("划词排除", Route(1, 0), "仅手动划词的应用"),
            ("录屏标记", Route(11, 0), "整理图文步骤"),
            ("进程录音", Route(11, 0), "仅录目标应用声音"),
            ("process loopback", Route(11, 0), "仅录目标应用声音"),
            ("应用音轨", Route(11, 0), "应用音轨"),
        ] {
            assert!(
                hits(query)
                    .iter()
                    .any(|h| h.route == route && h.target() == field),
                "{query}"
            );
        }
    }

    #[test]
    fn advanced_settings_are_found_without_expanding_them_first() {
        for (query, page) in [("自定义 CSS", 7), ("更新源地址", 5)] {
            let hit = hits(query)[0];
            assert!(hit.route == Route(page, 0));
            assert_eq!(hit.target(), query);
        }
    }

    #[test]
    fn display_and_backup_aliases_retain_safe_destinations() {
        assert!(hits("DPI").iter().any(|h| h.target() == "界面缩放" && h.route == Route(7, 0)));
        assert!(hits("清空截图历史").iter().any(|h| h.target() == "管理截图历史" && h.route == Route(8, 0)));
        assert!(hits("空间管理").iter().any(|h| h.target() == "空间管理" && h.route == Route(6, 0)));
    }

    #[test]
    fn proxy_search_goes_to_the_real_control_or_binding() {
        for q in ["启动翻译代理", "停止翻译代理", "翻译代理开关"] {
            let find = |query: &str| hits(query).into_iter()
                .find(|h| h.anchor == Anchor::Command(TOGGLE_PROXY)).unwrap();
            let status = find(q);
            assert_eq!(status.target(), "代理状态");
            let binding = find(&format!("{q} 改键"));
            assert!(binding.route == Route(0, SHORTCUTS_TAB));
            assert_eq!(binding.alternate().unwrap().target(), status.target());
        }
    }

    #[test]
    fn shortcut_terms_and_old_names_share_the_same_command() {
        for (query, tab) in [
            ("固定到屏幕", 0), ("截图贴图 快捷键", SHORTCUTS_TAB),
            ("Ctrl+Shift+F7", SHORTCUTS_TAB), ("截图贴图 改键", SHORTCUTS_TAB),
        ] {
            let rows: Vec<_> = hits(query).into_iter()
                .filter(|hit| hit.anchor == Anchor::Command(REGION_PIN)).collect();
            assert_eq!(rows.len(), 1, "{query}");
            assert_eq!(rows[0].route.1, tab, "{query}");
        }
        let rows = hits("图片翻译");
        assert!(rows.iter().any(|h| h.anchor == Anchor::Command(REGION_IMAGE_TRANSLATE)));
        assert!(rows.iter().any(|h| h.anchor == Anchor::Field("图片翻译") && h.route == Route(1, 0)));
        assert!(hits("编辑常用").iter().any(|h| h.route == Route(0, FAVORITES_TAB)));
    }
}
