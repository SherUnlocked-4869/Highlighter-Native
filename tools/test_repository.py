"""Check the index, including files force-added past .gitignore."""

from pathlib import Path, PurePosixPath
import subprocess
import unittest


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


class Repository(unittest.TestCase):
    def test_tracked_paths(self):
        files = subprocess.check_output(["git", "ls-files", "-z"], cwd=ROOT).decode()
        self.assertEqual([f for f in files.split("\0") if f and private_or_generated(f)], [])

    def test_path_classification(self):
        for f in ("dist/history/a.zip", "apps/ocr/target/t", "tests/.tmp4/a", "a/B.DB-wal",
                  "a/.env.local", "a/token.pfx", "a/TEST.SQLITE3", ".codex-attachments/x"):
            self.assertTrue(private_or_generated(f), f)
        for f in (".env.example", "apps/db.rs", "docs/distribution.md", "tools/setup/build.ps1"):
            self.assertFalse(private_or_generated(f), f)


if __name__ == "__main__":
    unittest.main()
