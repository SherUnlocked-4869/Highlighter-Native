"""Check the index, including files force-added past .gitignore."""

from pathlib import Path, PurePosixPath
import posixpath
import re
import subprocess
import unittest
from urllib.parse import unquote, urlsplit


ROOT = Path(__file__).resolve().parents[1]


def private_or_generated(name):
    p = PurePosixPath(name.casefold())
    return (
        p.parts[0] in {"dist", "target", ".codex-attachments"}
        or any(part.startswith(".tmp") for part in p.parts)
        or p.parts[:3] == ("apps", "ocr", "target")
        or (p.name != ".env.example" and (p.name == ".env" or p.name.startswith(".env.")))
        or p.suffix in {".pfx", ".key", ".p12", ".db", ".log", ".dmp"}
        or ".sqlite" in p.name or ".db-" in p.name
    )


def prose_lines(text):
    fence = None
    for line in text.splitlines():
        content = re.sub(r"^(?: {0,3}>[ \t]?)*", "", line)
        if fence:
            if re.fullmatch(r" {0,3}" + fence + r"[ \t]*", content):
                fence = None
        elif start := re.match(r" {0,3}(`{3,}|~{3,})", content):
            fence = start[1][0] + "{%d,}" % len(start[1])
        elif not content.startswith(("    ", "\t")):
            yield re.sub(r"(?<!`)(`+)(?!`).*?(?<!`)\1(?!`)", "", line)


def markdown_targets(name, text):
    for match in re.finditer(r"\]\(([^()\s]+)\)", "\n".join(prose_lines(text))):
        link = urlsplit(match[1])
        if not link.scheme and not link.netloc and link.path.lower().endswith((".md", ".mdc")):
            yield posixpath.normpath(posixpath.join(posixpath.dirname(name), unquote(link.path)))


def repeated_banners(reports):
    occurrences = {}
    for name, text in reports:
        # Report-specific details and relative link depths can vary in a shared notice.
        for line in prose_lines("\n".join(text.splitlines()[:12])):
            if not line.lstrip().startswith(">"):
                continue
            quote = re.sub(r"\]\([^)]*\)", "]", line.lstrip()[1:])
            quote = "".join(quote.split())
            if len(quote) >= 50:
                occurrences.setdefault((quote[:18], quote[-18:]), set()).add(name)
    return sorted(sorted(paths) for paths in occurrences.values() if len(paths) >= 4)


class Repository(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        output = subprocess.check_output(["git", "ls-files", "-z"], cwd=ROOT).decode()
        cls.files = set(output.rstrip("\0").split("\0"))

    def test_tracked_paths(self):
        self.assertEqual(sorted(f for f in self.files if private_or_generated(f)), [])

    def test_local_document_links(self):
        broken = []
        for name in sorted(self.files):
            if name.endswith((".md", ".mdc")):
                text = (ROOT / name).read_text(encoding="utf-8")
                broken.extend((name, path) for path in markdown_targets(name, text)
                              if path not in self.files)
        self.assertEqual(broken, [])

    def test_link_resolution(self):
        text = "[a](../a%20b.md#h) [b](https://example.org/b.md) [c](gone.md) [d](#x)"
        self.assertEqual(list(markdown_targets("docs/ref.md", text)), ["a b.md", "docs/gone.md"])

    def test_code_examples_are_not_links(self):
        text = """`[a](example.md)` [`b`](real.md) ``[`c`](hidden.md)``
    [d](indented.md)
  ````markdown
[e](fenced.md)
```
[f](still-hidden.md)
````
> ~~~
> [g](quoted.md)
> ~~~
[h](visible.md)"""
        self.assertEqual(list(markdown_targets("ref.md", text)), ["real.md", "visible.md"])

    def test_report_banners(self):
        reports = ((name, (ROOT / name).read_text(encoding="utf-8"))
                   for name in self.files if name.startswith("docs/benchmarks/") and name.endswith(".md"))
        self.assertEqual(repeated_banners(reports), [])

    def test_banner_matching(self):
        reports = [(str(i), f"# Report\n\n> **Before using these samples** batch {i} "
                            f"see [setup]({'../' * i}setup.md) for required conditions.")
                   for i in range(4)]
        self.assertEqual(repeated_banners(reports), [["0", "1", "2", "3"]])
        examples = [(name, f"~~~\n{text}\n~~~\n> Short note") for name, text in reports]
        self.assertEqual(repeated_banners(reports[:3] * 2 + examples), [])

    def test_path_classification(self):
        for f in ("dist/history/a.zip", "apps/ocr/target/t", "tests/.tmp4/a", "a/B.DB-wal",
                  "a/.env.local", "a/token.pfx", "a/TEST.SQLITE3", ".codex-attachments/x"):
            self.assertTrue(private_or_generated(f), f)
        for f in (".env.example", "apps/db.rs", "docs/distribution.md", "tools/setup/build.ps1"):
            self.assertFalse(private_or_generated(f), f)


if __name__ == "__main__":
    unittest.main()
