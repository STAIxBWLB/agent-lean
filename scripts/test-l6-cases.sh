#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
python3 -IB - <<'PY'
from pathlib import Path
from shutil import copyfile, copytree
from subprocess import run
import sys
from tempfile import TemporaryDirectory

# A crash, failed import or different behavioral failure must fail this check.
reasons = {
    1: ("padded uppercase key missed", "equivalent name missed"),
    2: ("quoted comma split the first field", "later quoted field or empty field lost"),
    3: ("public view out of order", "private record exposed"),
    4: ("count exceeded the limit", "third item requested"),
    5: ("valid limit 0 rejected", "invalid limit '-1' accepted"),
    6: (r"report miscounted 'a\nb'", r"preview miscounted 'a\nb'"),
}

for number, (baseline, wrong) in reasons.items():
    case = Path("fixtures/l6") / str(number)
    if not (case / "request.md").read_text(encoding="utf-8").strip():
        sys.exit(f"Case {number} has no request. Supply the task text.")
    for variant, reason in [("start", baseline), ("wrong", wrong), ("reference", None)]:
        with TemporaryDirectory() as tmp:
            tree = copytree(case / "start", Path(tmp) / "tree")
            if variant != "start":
                copyfile(case / f"{variant}.py", tree / "task.py")
            copyfile(case / "accept.py", tree / "accept.py")
            result = run([sys.executable, "-BEs", "accept.py"], cwd=tree,
                         text=True, capture_output=True, timeout=15)
            code, error = (1, reason + "\n") if reason else (0, "")
            if (result.returncode, result.stdout, result.stderr) != (code, "", error):
                sys.exit(f"Case {number} {variant} expected {code} and {error!r}, "
                         f"got {result.returncode}, {result.stdout!r}, {result.stderr!r}. "
                         "Check the fixture and its acceptance test.")
    print(f"Case {number} passed (start: {baseline}, wrong: {wrong}, reference: accepted)")
PY
