"""Verify the scorecard. Optional argument: the local evidence ZIP."""

import csv
from hashlib import sha256
import json
from pathlib import Path
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory
from zipfile import ZipFile

from inventory import AFTER, BASE, HERE, snapshot


def digest(content):
    return sha256(content).hexdigest()


def git(*args, **options):
    return subprocess.check_output(["git", *args], cwd=HERE.parents[1], **options)


def verify():
    protocol = json.loads((HERE / "protocol.json").read_bytes())
    data = json.loads((HERE / "evidence.json").read_bytes())
    with (HERE / "scorecard.csv").open(encoding="utf8") as f:
        rows = list(csv.DictReader(f))
    assert [r["condition"] for r in rows] == protocol["order"]
    assert len({r["transcript_sha256"] for r in rows}) == len(rows) == 9
    assert sorted(int(r["sample"]) for r in rows) == list(range(1, 10))
    for name in ("probes.rs", "protocol.json"):
        pinned = git("show", data["preregistration"] + ":tools/context-audit/" + name)
        assert (HERE / name).read_bytes() == pinned
    before = snapshot(BASE)
    minimal = git("show", AFTER + ":AGENTS.md")
    domain = b"".join(before["docs/todo/handoff.md"].splitlines(True)[75:118])
    roots = {"A": before["AGENTS.md"], "B": minimal + "待办文件导入先读 docs/todo/handoff.md。\n".encode(),
             "C": minimal}
    for group, text in roots.items():
        assert digest(text) == data["variants"][group]["resident_sha256"]
    scores = {group: [] for group in roots}
    for row in rows:
        group = row["condition"]
        case = data["trials"][row["sample"]]
        assert case["condition"] == group
        assert int(row["resident_bytes"]) == len(roots[group])
        reads = [p for p in case["opened"] if ".md" in p]
        assert ",".join(reads) == row["requested_md"]
        if group == "A":
            assert len(reads) == 1 and reads[0].startswith("docs/handoff.md:1:")
            end = int(reads[0].rsplit(":", 1)[1])
            body = b"\n".join(before["docs/handoff.md"].splitlines()[:end])
        elif group == "B":
            assert reads == ["docs/todo/handoff.md"]
            body = domain.rstrip(b"\n")
        else:
            assert not reads
            body = b""
        assert int(row["requested_bytes"]) == len(body)
        passed = set(case["passed"])
        probes = "".join(str(int(f"probe_{n}" in passed)) for n in range(1, 8))
        assert probes == row["probe_1_to_7"]
        assert len(passed) - probes.count("1") == int(row["regular_passed"]) == 11
        judgment = row["judge_1_to_4"]
        assert len(judgment) == 4 and set(judgment) <= {"0", "1"}
        score = 2 + 2 * probes.count("1") + judgment.count("1")
        assert score == int(row["score"])
        scores[group].append(score)
    assert all(len(v) == protocol["replicates"] for v in scores.values())
    winner = "C"
    for group in ["B", "A"]:
        if median(scores[group]) >= median(scores[winner]) + 2:
            winner = group
    print(scores, "selected", winner)
    assert winner == "C"
    if len(sys.argv) > 1:
        with ZipFile(sys.argv[1]) as archive, TemporaryDirectory(
            prefix=".tmp-audit-check-", dir=HERE.parents[1]
        ) as directory:
            subprocess.run(["git", "init", "-q"], cwd=directory, check=True)
            for path in protocol["scope"]:
                file = Path(directory) / path
                file.parent.mkdir(exist_ok=True, parents=True)
                file.write_bytes(before[path])
            for row in rows:
                number = row["sample"]
                patch = archive.read(f"patches/{number}.patch")
                assert digest(patch) == data["trials"][number]["patch_sha256"]
                assert digest(archive.read(f"blind/{number}.txt")) == row["blind_sha256"]
                subprocess.run(["git", "apply", "--check", "--no-index", "-"],
                               cwd=directory, input=patch, check=True)
            print("Verified all blind inputs and patches")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Verification requires Python assertions")
    verify()
