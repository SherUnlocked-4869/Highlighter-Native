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


def markdown_targets(name, text):
    for match in re.finditer(r"\]\(([^()\s]+)\)", text):
        link = urlsplit(match[1])
        if not link.scheme and not link.netloc and link.path.lower().endswith((".md", ".mdc")):
            yield posixpath.normpath(posixpath.join(posixpath.dirname(name), unquote(link.path)))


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

    def test_path_classification(self):
        for f in ("dist/history/a.zip", "apps/ocr/target/t", "tests/.tmp4/a", "a/B.DB-wal",
                  "a/.env.local", "a/token.pfx", "a/TEST.SQLITE3", ".codex-attachments/x"):
            self.assertTrue(private_or_generated(f), f)
        for f in (".env.example", "apps/db.rs", "docs/distribution.md", "tools/setup/build.ps1"):
            self.assertFalse(private_or_generated(f), f)


if __name__ == "__main__":
    unittest.main()
