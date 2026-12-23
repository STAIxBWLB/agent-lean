#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
python3 -IB - <<'PY'
import json
from pathlib import Path
from shutil import copyfile, copytree
from subprocess import run
import sys
from tempfile import TemporaryDirectory

# Exact failures in order: unmet on start, lost on wrong, unmet on wrong.
expected = {
    1: (["padded", "equivalent"], ["zero_value", "missing_list"], ["padded", "equivalent"]),
    2: (["quoted_first", "quoted_later", "escaped_quote", "empty_row", "quoted_empty", "header"],
        ["empty_fields"], ["quoted_later", "quoted_empty"]),
    3: (["public_order", "internal_order", "staff_page"], ["public_visibility"], ["public_order"]),
    4: (["limit", "no_lookahead", "zero", "remaining"],
        ["false_items"], ["no_lookahead", "zero", "remaining"]),
    5: (["zero", "disabled"], ["negative", "overflow"], []),
    6: (["report_tail", "report_single", "preview_tail", "preview_single"],
        ["report_form_feed", "report_carriage", "report_unicode"], ["preview_tail", "preview_single"]),
}

for number, (initial, lost, unmet) in expected.items():
    case = Path("fixtures/l6") / str(number)
    if not (case / "request.md").read_text(encoding="utf-8").strip():
        sys.exit(f"Case {number} has no request. Supply the task text.")
    for variant, regressions, failures in [
        ("start", [], initial), ("wrong", lost, unmet), ("reference", [], []),
    ]:
        with TemporaryDirectory() as tmp:
            tree = copytree(case / "start", Path(tmp) / "tree")
            if variant != "start":
                target = "reports.py" if (number, variant) == (6, "wrong") else "task.py"
                copyfile(case / f"{variant}.py", tree / target)
            copyfile(case / "accept.py", tree / "accept.py")
            copyfile(case.parent / "grade.py", tree / "grade.py")
            result = run([sys.executable, "-BEs", "grade.py"], cwd=tree,
                         text=True, capture_output=True, timeout=15)
            report = dict(baseline_failed=regressions, acceptance_failed=failures,
                          regressions=len(regressions), status="failed" if failures else "passed")
            code = int(bool(regressions or failures))
            if (result.returncode, result.stdout, result.stderr) != (code, json.dumps(report) + "\n", ""):
                sys.exit(f"Case {number} {variant} expected {code} and {report}, "
                         f"got {result.returncode}, {result.stdout!r}, {result.stderr!r}. "
                         "Check the fixture and its grading inventory.")
            print(f"Case {number} {variant}: {result.stdout.strip()}")
PY
