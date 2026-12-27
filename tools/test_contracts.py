"""Run the named Rust checks and reject a green run with a missing test group."""

import re
import subprocess
from pathlib import Path


def check(package, target, *filters):
    result = subprocess.run(
        ["cargo", "test", "--locked", "--offline", "-p", package, *target,
         "--", "--format", "pretty", *filters],
        cwd=Path(__file__).resolve().parents[1], stdout=subprocess.PIPE, encoding="utf-8",
    )
    print(result.stdout, end="")
    result.check_returncode()
    passed = re.findall(r"^test (\S+) \.\.\. ok$", result.stdout, re.MULTILINE)
    missing = [f for f in filters if not any(f in t for t in passed)]
    if missing:
        raise SystemExit(f"{package}: no passing tests for {missing}")


if __name__ == "__main__":
    check("highlighter-host", ["--lib"],
          "only_layout_probes", "startup_opens_the_native", "managed_folders_exclude",
          "tray::tests::", "pin_pass_", "todo::import_file::")
    check("highlighter-native", ["--bin", "highlighter-native"],
          "directory_matches_route_ownership", "battery::readings::tests::")
