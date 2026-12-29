"""Check the locked Windows graphs without building or launching the apps."""

import json
from pathlib import Path
import re
import subprocess
import unittest


ROOT = Path(__file__).resolve().parents[1]
OCR = ROOT / "apps/ocr"
INFERENCE = {"highlighter-ocr", "ort", "ort-sys", "paddle-ocr-rs"}
GUI = {"gpui", "gpui_platform", "gpui_platform_windows"}
DIAGNOSTICS = {
    "highlighter-host": {"session-probe", "ui-test-fixtures", "selection-timing"},
    "highlighter-native": {"input-probe", "frame-probe"},
    "paste-lab": {"overlap-probe", "selection-timing"},
    "platform-win": {"selection-timing", "ui-test-fixtures"},
}


def cargo(directory, *args):
    return subprocess.check_output(["cargo", *args], cwd=directory, encoding="utf-8")


def violations(tree, forbidden):
    errors = set()
    for line in tree.splitlines():
        if not line:
            continue
        package, features = line.removesuffix(" (*)").split("|")
        name = package.split()[0]
        if name in forbidden:
            errors.add(name)
        for feature in DIAGNOSTICS.get(name, set()).intersection(features.split(",")):
            errors.add(f"{name}/{feature}")
    return errors


class ProcessBoundaries(unittest.TestCase):
    def check_graph(self, directory, packages, forbidden):
        tree = cargo(
            directory, "tree", "--locked", "--offline", "--target", "x86_64-pc-windows-msvc",
            "--edges", "normal", "--prefix", "none", "--format", "{p}|{f}",
            *(f"--package={name}" for name in packages),
        )
        self.assertTrue(tree.strip())
        self.assertEqual(violations(tree, forbidden), set())

    def test_native_processes(self):
        self.check_graph(
            ROOT, ["highlighter-host", "platform-win", "paste-lab", "highlighter-battery", "hl-recorder"],
            GUI | INFERENCE,
        )

    def test_ui(self):
        self.check_graph(ROOT, ["highlighter-native"], INFERENCE)

    def test_ocr(self):
        manifest = cargo(OCR, "locate-project", "--workspace", "--message-format", "plain")
        self.assertEqual(Path(manifest.strip()).resolve(), OCR / "Cargo.toml")
        self.check_graph(OCR, ["highlighter-ocr"], GUI)

    def test_ocr_payload(self):
        setup = ROOT / "tools/setup"
        entries = json.loads((OCR / "resources.json").read_text(encoding="utf-8"))
        names = [entry["name"] for entry in entries]
        self.assertEqual(len(set(names)), 4)
        build = (setup / "build.ps1").read_text(encoding="utf-8")
        required = re.search(r"(?m)^\$required\s*=\s*(.+)", build)
        self.assertIsNotNone(required)
        self.assertCountEqual(re.findall(r"'([^']+)'", required[1]), names)

        # The engine loads the DLL first. The order of the three model arguments matters.
        source = (OCR / "src/main.rs").read_text(encoding="utf-8")
        engine = source.split("fn engine()", 1)[1].split("\n}", 1)[0]
        loaded = re.findall(r'root\.join\("([^"]+)"\)', engine)
        self.assertCountEqual(loaded, names)
        sources = {entry["name"]: entry["source"] for entry in entries}
        self.assertEqual(sources[loaded[0]], "onnxruntime.dll")
        for name, role in zip(loaded[1:], ("det", "cls", "rec")):
            self.assertRegex(sources[name], rf"_{role}_.*\.onnx$")

        licenses = re.findall(r"(?m)^\s*'([^']+)' *= *'onnxruntime-([^']+\.txt)'", build)
        notices = ["LICENSE.txt", "ThirdPartyNotices.txt"]
        self.assertCountEqual(licenses, [(f"hl-ort-{file}", file) for file in notices])
        nsis = (setup / "HighlighterNative.nsi").read_text(encoding="utf-8")
        macro = nsis.split("!macro ocr_files ACTION", 1)[1].split("!macroend", 1)[0]
        files = re.findall(r'(?m)^\s*!insertmacro\s+\$\{ACTION\}\s+"([^"]+)"', macro)
        self.assertCountEqual(files, ["highlighter-ocr.exe", *names, *(name for name, _ in licenses)])

    def test_transitive_and_repeated_cargo_entries(self):
        tree = (
            "highlighter-host v1.0.0 (path with spaces)|default,ui-test-fixtures\n"
            "wrapper v1.0.0|default\n"
            "gpui v0.3.0|windows-manifest\n"
            "ort-sys v1.0.0|load-dynamic\n"
            "platform-win v1.0.0|selection-timing,ui-test-fixtures (*)\n"
            "unrelated v1.0.0|selection-timing\n"
        )
        self.assertEqual(
            violations(tree, GUI | INFERENCE),
            {
                "highlighter-host/ui-test-fixtures", "platform-win/selection-timing",
                "platform-win/ui-test-fixtures", "gpui", "ort-sys",
            },
        )


if __name__ == "__main__":
    unittest.main()
