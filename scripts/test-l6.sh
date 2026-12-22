#!/bin/sh
set -eu
cd "$(dirname "$0")"
python3 -I - <<'PY'
import json
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory


def run(script, data, ok=True, reason=None):
    result = subprocess.run([sys.executable, "-I", script], input=json.dumps(data) if data is not None else "{",
                            capture_output=True, text=True)
    assert result.returncode == (0 if ok else 1), (script, result.returncode)
    assert "private-marker" not in result.stderr + result.stdout
    assert "Traceback" not in result.stderr
    if reason:
        assert result.stderr.strip() == reason and not result.stdout
    else:
        assert bool(result.stderr) != ok
    return json.loads(result.stdout) if result.stdout else None


run("l6-preflight.py", None, False, "Invalid JSON. Supply a well-formed fixture object.")
run("l6-preflight.py", {}, False, "Missing or invalid root. Supply an absolute directory.")
with TemporaryDirectory() as tmp:
    base = Path(tmp).resolve()
    live = {name: str(base / name) for name in ("default", "orca")}
    for folder in live.values():
        Path(folder).mkdir()
        for name in ("settings", "history"):
            (Path(folder) / name).write_text("private-marker")
    rules = {"all-on": ["alean"], "lean-off": ["ponytail-full"], "all-off": []}

    def trial(n):
        root = base / f"trial-{n}"
        root.mkdir()
        profiles = {}
        for arm in rules:
            profiles[arm] = {}
            for slot in ("HOME", "CLAUDE_CONFIG_DIR", "cache", "work"):
                folder = root / f"{arm}-{slot}"
                folder.mkdir()
                profiles[arm][slot] = str(folder)
        delivery = {a: dict(parent=r, subagent=r) for a, r in rules.items()}
        return dict(root=str(root), production=live, profiles=profiles, delivery=delivery)

    data = trial(1)

    def check(ok=False):
        records = run("l6-preflight.py", data, ok)
        assert len(records) == 3 and all(r["valid"] for r in records) == ok
        assert tmp not in json.dumps(records)
        return records

    for record in check(True):
        for role in ("parent", "subagent"):
            counts = record["counts"][role]
            for rule in ("alean", "ponytail-full"):
                assert counts[rule] == rules[record["arm"]].count(rule)
    run("l6-preflight.py", dict(data, production=dict(live, orca=str(base / "private-marker"))),
        False, "Unavailable production.orca. Supply an existing canonical directory.")
    root = Path(data["root"])
    protected = [root, base, root / "all-on-HOME"]
    alias = root.with_name(root.name.upper()) / "all-on-HOME"
    if alias.exists() and alias.samefile(protected[-1]):
        protected.append(alias)
    for folder in protected:
        data["production"] = dict(live, orca=str(folder))
        assert all(not record["isolated"] for record in check())
    data["production"] = live
    profile = data["profiles"]["lean-off"]
    slot = "CLAUDE_CONFIG_DIR"
    config = profile.pop(slot)
    check()
    for value in ("", *live.values(), data["profiles"]["all-on"][slot]):
        profile[slot] = value
        check()
    profile[slot] = config
    cache = Path(profile["cache"])
    cache.rmdir()
    for target in (live["orca"], data["profiles"]["all-off"]["cache"]):
        cache.symlink_to(target, target_is_directory=True)
        check()
        cache.unlink()
    cache.mkdir()
    for folder in (data["root"], profile["HOME"], config, profile["work"]):
        instruction = Path(folder) / "CLAUDE.md"
        instruction.write_text("@../private-marker")
        check()
        instruction.unlink()
    for arm, expected in rules.items():
        for role in ("parent", "subagent"):
            delivery = data["delivery"][arm]
            del delivery[role]
            check()
            for wrong in (["private-marker"], ["alean", "ponytail-full"],
                          expected * 2 if expected else ["alean"], [] if expected else None):
                delivery[role] = wrong
                check()
            delivery[role] = expected
    # A binary on PATH cannot supply delivery evidence.
    binary = base / "alean"
    binary.touch(mode=0o755)
    import os
    os.environ["PATH"] = str(base)
    data["delivery"]["all-on"]["parent"] = []
    check()
    data["delivery"]["all-on"]["parent"] = ["alean"]
    (Path(config) / "sessions").mkdir()
    check()
    data = trial(2)
    check(True)
    for folder in live.values():
        assert {p.name: p.read_text() for p in Path(folder).iterdir()} == {
            "settings": "private-marker", "history": "private-marker"}

a = dict(case=1, repeat=1, arm="all-on", valid=True, status="passed",
         regressions=0, billed_usd=0, tokens=10, retries=0, changed_lines=4,
         unnecessary_lines=0, unnecessary_dependencies=0, elapsed_s=2.5)
b = dict(a, arm="lean-off", tokens=12, regressions=1, billed_usd=None)
rows = [a, b, dict(a, arm="all-off"), dict(a, repeat=2, valid=False, billed_usd=7),
        dict(b, repeat=2), dict(a, repeat=3, status="interrupted"),
        dict(b, repeat=3, status="failed"), dict(a, repeat=4, regressions=None)]
sheet = run("l6-score.py", rows)
attempts = sheet["attempts"]
assert len(attempts) == len(rows) and attempts[3]["billed_usd"] == 7
assert attempts[0]["billed_usd"] == 0 and attempts[1]["billed_usd"] is None
assert attempts[-1]["success"] is None
first, invalid, failed, missing = [p["delta"] for p in sheet["differences"]]
assert first["success"] == 1 and first["tokens"] == -2 and first["billed_usd"] is None
assert failed["success"] == 0 and invalid is None and missing is None
for bad, reason in (
    (None, "Invalid JSON. Supply a well-formed JSON array of attempts."),
    ({}, "Expected an array. Supply one JSON array of attempts."),
    ([a, a], "Row 2 duplicate arm. Keep one attempt per case, repeat and arm."),
    ([a, {k: v for k, v in b.items() if k != "valid"}], "Row 2 missing valid. Add the required field."),
    ([dict(a, valid="false")], "Row 1 requires a boolean for valid. Use true or false."),
    ([dict(a, token=10)], "Row 1 has unknown fields. Check names against docs/l6-evaluation.md."),
    ([dict(a, tokens=-1)], "Row 1 invalid tokens. Use a nonnegative integer or null."),
    ([a, dict(b, tokens=1.5)], "Row 2 invalid tokens. Use a nonnegative integer or null."),
):
    run("l6-score.py", bad, False, reason)
print("L6 synthetic isolation, delivery and score checks passed")
PY
