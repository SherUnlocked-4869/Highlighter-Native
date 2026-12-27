"""Rebuild the statement index from immutable Git blobs. No model calls."""

import collections
import csv
import difflib
import io
import json
import posixpath
import re
import subprocess
import sys
import zipfile
from pathlib import Path


HERE = Path(__file__).resolve().parent
BASE = json.loads((HERE / "protocol.json").read_bytes())["source"]
AFTER = "aca944ee250eae3a30dffc8c566c726b738a3200"
CLASSES = {"D": "重复代码或类型", "M": "可由机制执行", "J": "判断或取舍"}
HOST = "apps/host/src/"
HOME = "apps/ui/src/home/"
ARCH = "tools/test_architecture.py"
SETUP = "tools/setup/test-entrypoints.py"
NAV = HOME + "navigation.rs"
PATHS = "tools/test_repository.py"
# Observed pre-audit checkout lengths. These six files had CRLF or mixed endings.
WORKTREE = {
    "docs/benchmarks/warm-boundary.md": 17443,
    "docs/navigation-redesign/README.md": 12456,
    "docs/navigation-redesign/entry-matrix.md": 28834,
    "docs/navigation-redesign/implementation.md": 18758,
    "docs/navigation-redesign/surfaces.md": 18468,
    "docs/navigation-redesign/visual.md": 17847,
}
ROOT_RULES = {
    3: [("J", "强制阅读"), ("J", "反馈优先"), ("J", "旧排期")],
    7: [("D", HOME + "battery.rs"), ("J", "外设优先级"), ("M", HOME + "battery/readings.rs"),
        ("J", "禁止控制设备和参考原版电量"), ("J", "独立页面范围"),
        ("D", HOST + "recording"), ("D", HOST + "recording"), ("J", "旧范围入口")],
    8: [("J", "按风险验证及样本选择"), ("J", "失效例外")],
    9: [("J", "实机反馈的证据权重")] * 4 + [("J", "操作授权")],
    10: [("J", "历史排序"), ("J", "历史排序"), ("M", SETUP), ("J", "长测暂停")],
    11: [("M", HOST + "tray.rs + lib.rs"), ("J", "演示授权"), ("M", SETUP + " + Host::home_args")],
    15: [("M", ARCH), ("J", "原版只读"), ("J", "外部写入及启动授权")],
    16: [("J", "数据选择"), ("J", "临时目录与清理授权"), ("M", PATHS + " (文件名)"),
         ("J", "已有工作和原件所有权")],
    17: [("J", "提交与推送授权"), ("J", "交付口径"), ("J", "安装授权")],
}


def snapshot(rev):
    data = subprocess.check_output(["git", "archive", "--format=zip", rev], cwd=HERE.parents[1])
    with zipfile.ZipFile(io.BytesIO(data)) as z:
        return {n: z.read(n) for n in z.namelist() if not n.endswith("/")}


def split(line, table, root):
    cells = re.split(r"(?<!\\)\|", line.strip("|")) if table else [line]
    boundary = r"(?<=[。；！？])" + (r"|(?<=按需读取，)" if root else "")
    for col, cell in enumerate(cells, 1):
        for clause in re.split(boundary, cell):
            clause = clause.strip()
            if re.search(r"[\w\u4e00-\u9fff]", clause):
                yield col, clause


CHECKS = [
    (r"手动选择安装目录|手选安装目录|安装目录可.*选|安装快捷方式|安装目录.*手选", SETUP),
    (r"托盘.*点击位置|菜单.*点击.*屏|托盘.*双击.*单击|左键单击截图", HOST + "tray.rs"),
    (r"生产入口.*(?:副屏|单屏)|普通启动.*副屏|强加 .*secondary|正式入口.*副屏", HOST + "lib.rs + " + SETUP),
    (r"手动穿透|逐张开启|单张.*穿透|默认.*不穿透", HOST + "surface/pin.rs"),
    (r"按需.*电量|电量.*按需|电量.*不轮询", HOME + "battery/readings.rs"),
    (r"托盘不.*GPUI|不引入 GPUI|OCR.*独立进程|独立.*OCR.*工作区|探针.*默认关闭", ARCH),
    (r"禁止提交.*(?:凭据|产物)|不提交.*(?:产物|密钥)|分发产物.*不提交", PATHS),
    (r"构建号.*(?:上限|冲突|拒绝)|版本号.*修订号", "tools/setup/test-build-info.ps1"),
    (r"CSV.*(?:行号|双引号|128 列)|跳过.*默认.*勾选|导入.*500 项|不按标题.*绑定", HOST + "todo/import_file/tests.rs"),
    (r"历史报告，旧命令和后续安排停用|不再运行测试", PATHS + " (跨报告重复指令)"),
]
POLICY = re.compile(r"授权|优先|不再|暂停|待确认|开发顺序|接手|新会话|建议|搁置|暂缓|不推送|自行安装|取舍|排期|明确要求|判断|预期|先读|代价|风险|验收|推荐|体验|暂不|考虑|原则|计划|权衡|切勿|先征得")
HISTORY = re.compile(r"已制包|制包源码|安装包|已交付|用户反馈|用户已|已纳入|待用户|构建号|未启动|未安装|未运行|未打包|未改版本|未推送|本轮|本次|项通过|2026-12-|字节|离线验证|已提交|未签名|实机待|待实机|结果待|合成测试|已验证|P95|中位数")
INSTRUCTIONS = re.compile(r"不要|不得|必须|优先|后续|先读|禁止|明确要求|开发时|保留|按需|仅允许|需要|避免|建议|应当|只允许|授权|下一步|搁置|不再|继续开发")
FEATURES = [
    (r"录制|视频|音轨|录屏|导出项目", HOST + "recording"),
    (r"剪贴板|粘贴|剪切板", "apps/ui/src/clipboard"),
    (r"外设|电量|迈从", HOME + "battery"),
    (r"待办|清单|到期|前置任务", HOST + "todo"),
    (r"用量|定价|会话|账本", HOST + "usage"),
    (r"划词|选文", "tools/paste-lab"),
    (r"截图|贴图|长图|画布|画笔|标注|马赛克", HOST + "surface"),
    (r"文字识别|识字|OCR", HOST + "local_ocr"),
    (r"安装向导|校验文件|安装目录|构建脚本", "tools/setup"),
    (r"本地搜索|Everything", "apps/ui/src/local_search.rs"),
    (r"菜单|侧栏|页面|主窗|设置页", HOME.rstrip("/")),
]


def classify(path, line, col, idx, text, source, context):
    if path == "AGENTS.md":
        return ROOT_RULES[line][idx]
    if path == "apps/ocr/README.md":
        if line in (9, 10, 14, 16, 17, 18, 19, 20, 21):
            return "M", ARCH
        if 26 < line < 32 or line == 3:
            return "D", HOST + "local_ocr/paddle.rs + apps/ocr/src"
    if path.endswith("entry-matrix.md") and (13 <= line <= 25 or 33 <= line <= 58 or line >= 66):
        if col <= 3 or (33 <= line <= 58 and col in (4, 7)):
            return "D", NAV + " + search.rs (旧版目录)"
        return "J", "建议位置或问题判断"
    if path.endswith("/surfaces.md") and context.startswith("|") and col <= 3:
        return "D", "apps/ui/src/home + apps/host/src (入口索引)"
    for pattern, check in CHECKS:
        if re.search(pattern, text):
            return "M", check
    if POLICY.search(text):
        return "J", "优先级、授权或体验判断"
    for link in re.findall(r"\]\(([^)#]+)", text):
        p = posixpath.normpath(posixpath.join(posixpath.dirname(path), link))
        if p in source and p.endswith((".rs", ".ps1", ".nsi", ".toml", ".json", ".py")):
            return "D", p
    for literal in re.findall(r"\x60([^\x60]+)\x60", text):
        if literal in source and not literal.endswith(".md"):
            return "D", literal
    if not INSTRUCTIONS.search(text):
        if (path.endswith("handoff.md") or "台账" in context
                or re.search(r"已实现|已接入|源码已|当前实现|现有|当前源码|默认关闭|\.rs\b|::[A-Za-z_]", text)):
            for pattern, location in FEATURES:
                if re.search(pattern, text):
                    return "D", location
            if path.endswith("usage-handoff.md"):
                return "D", HOST + "usage"
            if path.endswith("local-search-crash-handoff.md"):
                return "D", "apps/ui/src/local_search.rs"
            if path.endswith("region-recording-handoff.md"):
                return "D", HOST + "recording"
            for pattern, location in FEATURES:
                if re.search(pattern, context):
                    return "D", location
    if HISTORY.search(text):
        return "J", "实机复验或交付判断"
    return "J", "方案、取舍或后续安排"


def audience(path, removed, line, text, changed):
    if path == "AGENTS.md" or removed:
        return "代理"
    if path == "apps/ocr/README.md" and line not in (11, 12):
        return "代理"
    if path == "README.md" and (line in (11, 23, 37, 108) or 96 <= line <= 106):
        return "代理"
    if changed and re.search("旧命令|不再运行测试|后续工作按|后续按|接手后续|新会话|接手提示|后续工作见|交接要求|下一步按|下一批按|交接文档|先修新增|历史流程已停用", text):
        return "代理"
    return "资料"


def record_only(text):
    return not INSTRUCTIONS.search(text) and (
        HISTORY.search(text) or re.fullmatch(
            r"[-*> ]*(?:完成|已完成|已交付|P[0-9]|未验证|已验证|通过|待确认|未通过|[0-9.,% ±]+(?:ms|MiB|秒)?)",
            text,
        )
    )


def generate(directory):
    before, after = snapshot(BASE), snapshot(AFTER)
    paths = sorted(p for p in before if p.lower().endswith((".md", ".mdc", ".mdx", ".cursorrules"))
                   or "/.cursor/rules/" in "/" + p.lower())
    assert len(paths) == 108 and not any(p.lower().split("/")[-1] == "skill.md" for p in paths)
    directory.mkdir(exist_ok=True, parents=True)
    with (HERE / "scorecard.csv").open(encoding="utf8") as f:
        reads = collections.Counter(row["requested_md"].split(":")[0] for row in csv.DictReader(f))
    with (directory / "statements.csv").open("w", encoding="utf-8-sig", newline="") as s, (
        directory / "files.csv"
    ).open("w", encoding="utf-8-sig", newline="") as f:
        statements = csv.writer(s, lineterminator="\n")
        files = csv.writer(f, lineterminator="\n")
        files.writerow(["文件", "Git字节", "原工作区字节", "结果Git字节", "处置", "主动打开次数", "常驻次数",
                        "重复", "机制", "判断", "非指令资料"])
        statements.writerow(["文件", "行", "表列", "行内序号", "用途", "类别", "依据或机制", "原句", "原行变更"])
        for p in paths:
            old = before[p].decode().splitlines()
            new = after.get(p, b"").decode().splitlines()
            matches = difflib.SequenceMatcher(None, old, new, autojunk=False).get_matching_blocks()
            same = {i + 1 for a, _, length in matches for i in range(a, a + length)}
            counts = collections.Counter()
            heading = ""
            for n, line in enumerate(old, 1):
                if line.startswith("#"):
                    heading = line
                if line.startswith("|") and n < len(old) and re.fullmatch(r"[| :-]+", old[n]):
                    continue
                if not line.strip() or re.fullmatch(r'\s*(?:<a .+</a>|[| :-]+|#{1,6} .+)\s*', line):
                    continue
                audience_type = audience(p, not new, n, line, n not in same)
                parts = list(split(line, line.startswith("|"), p == "AGENTS.md"))
                if p == "AGENTS.md":
                    assert len(parts) == len(ROOT_RULES[n]), n
                for i, (col, text) in enumerate(parts):
                    scope = audience_type
                    if scope == "代理" and p != "AGENTS.md" and record_only(text):
                        scope = "记录"
                    key, reason = (classify(p, n, col, i, text, before, line + " " + heading)
                                   if scope == "代理" else ("", ""))
                    if scope == "代理":
                        assert n not in same and key in CLASSES and reason
                    counts[key] += 1
                    if text.startswith(("=", "+", "-", "@")):
                        text = "'" + text
                    statements.writerow([p, n, col, i+1, scope, CLASSES.get(key, ""), reason, text,
                                         "是" if n not in same else "否"])
            state = "移除" if not new else "精简或修链" if old != new else "保留资料"
            files.writerow([p, len(before[p]), WORKTREE.get(p, len(before[p])), len(after.get(p, b"")),
                            state, reads[p], 9 if p == "AGENTS.md" else 0,
                            *[counts[c] for c in ("D", "M", "J", "")]])


if __name__ == "__main__":
    generate(Path(sys.argv[1]))
