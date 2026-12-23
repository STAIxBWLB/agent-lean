#!/bin/sh
# L6_TMP_PARENT: an existing absolute directory for the fixtures instead of /tmp, for a machine
# with an instruction entry (CLAUDE.md, CLAUDE.local.md, AGENTS.md or .claude) in /tmp or above.
set -eu
cd "$(dirname "$0")"
python3 -I - <<'PY'
import json
import os
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory


def run(script, data, ok=True, reason=None, error=None):
    """data: a value, or a string of raw JSON. reason: refused without a sheet. error: with one."""
    text = data if isinstance(data, str) else json.dumps(data) if data is not None else "{"
    result = subprocess.run([sys.executable, "-I", script], input=text, capture_output=True, text=True)
    assert result.returncode == (0 if ok else 1), (script, result.returncode, result.stderr)
    assert "private-marker" not in result.stderr + result.stdout
    assert "Traceback" not in result.stderr
    if reason:
        assert result.stderr.strip() == reason and not result.stdout
    else:
        assert bool(result.stderr) != ok
    assert error is None or result.stderr.strip() == error, result.stderr
    return json.loads(result.stdout) if result.stdout else None


run("l6-preflight.py", None, False, "Invalid JSON. Supply a well-formed fixture object.")
run("l6-preflight.py", {}, False, "Missing or invalid root. Supply an absolute directory.")
# Not TMPDIR: it may lie below a home directory, whose own .claude refuses every root there.
chosen = os.environ.get("L6_TMP_PARENT")
if chosen and not (os.path.isabs(chosen) and os.path.isdir(chosen)):
    sys.exit("Unusable L6_TMP_PARENT. Set it to an existing absolute directory.")
with TemporaryDirectory(dir=chosen or "/tmp") as tmp:
    base = Path(tmp).resolve()
    live = {name: str(base / name) for name in ("default", "orca")}
    for folder in live.values():
        Path(folder).mkdir()
        for name in ("settings", "history"):
            (Path(folder) / name).write_text("private-marker")
    rules = {"all-on": ["alean"], "lean-off": ["ponytail-full"], "all-off": []}

    def trial(n):
        root = base / f"trial-{n}"
        root.mkdir(parents=True)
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

    def check(ok=False, arm=None, error=None):
        """arm: the only invalid arm, by its delivery. Otherwise a refusal is one of isolation."""
        if arm:
            error = f"Invalid {arm} delivery. Check parent and subagent counts against the protocol."
        records = run("l6-preflight.py", data, ok, error=error)
        assert len(records) == 3 and all(r["valid"] for r in records) == ok
        for record in records:
            assert record["isolated"] == (ok or arm is not None)
            assert record["valid"] == (ok or arm is not None and record["arm"] != arm)
        assert tmp not in json.dumps(records)
        return records

    for record in check(True):
        for role in ("parent", "subagent"):
            counts = record["counts"][role]
            for rule in ("alean", "ponytail-full"):
                assert counts[rule] == rules[record["arm"]].count(rule)

    def rehearse(parent):
        env = dict(os.environ, L6_TMP_PARENT=str(parent), L6_NESTED="1")
        return subprocess.run(["sh", "test-l6.sh"], env=env, capture_output=True, text=True)

    # A chosen parent is used, and the ancestor check stays on there. A nested run skips this, or
    # it would start itself without end if the check were broken.
    if "L6_NESTED" not in os.environ:
        clean, dirty = base / "clean", base / "dirty"
        clean.mkdir()
        os.utime(clean, (0, 0))
        passed = rehearse(clean)
        assert passed.returncode == 0, passed.stderr
        # Its own directory was made and removed there.
        assert clean.stat().st_mtime > 0 and not any(clean.iterdir())
        dirty.mkdir()
        (dirty / "AGENTS.md").touch()
        refused = rehearse(dirty)
        assert refused.returncode and "Instruction entry above root." in refused.stderr, refused.stderr
        refused = rehearse("relative")
        assert refused.returncode and refused.stderr.startswith("Unusable L6_TMP_PARENT."), refused.stderr

    run("l6-preflight.py", dict(data, production=dict(live, orca=str(base / "private-marker"))),
        False, "Unavailable production.orca. Supply an existing canonical directory.")
    root = Path(data["root"])
    protected = [root, base, root / "all-on-HOME"]
    alias = root.with_name(root.name.upper()) / "all-on-HOME"
    if alias.exists() and alias.samefile(protected[-1]):
        protected.append(alias)
    for folder in protected:
        data["production"] = dict(live, orca=str(folder))
        check(error="production.orca overlaps root. Separate the fixture trees.")
    # An overlap is reported with its records even if the other path is unavailable.
    data["production"] = dict(default=str(base), orca=str(base / "private-marker"))
    check(error="production.default overlaps root. Separate the fixture trees.")
    # The two production stand-ins are compared with each other as well.
    outer = base / "outer"
    inner = outer / "inner"
    inner.mkdir(parents=True)
    for default, orca in ((outer, outer), (outer, inner), (inner, outer)):
        data["production"] = dict(default=str(default), orca=str(orca))
        check(error="production.default overlaps production.orca. Separate the fixture trees.")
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
    for changed, expected in rules.items():
        for role in ("parent", "subagent"):
            delivery = data["delivery"][changed]
            del delivery[role]
            check(arm=changed)
            for wrong in (["private-marker"], ["alean", "ponytail-full"],
                          expected * 2 if expected else ["alean"], [] if expected else None):
                delivery[role] = wrong
                check(arm=changed)
            delivery[role] = expected
    # A binary on PATH cannot supply delivery evidence.
    binary = base / "alean"
    binary.touch(mode=0o755)
    os.environ["PATH"] = str(base)
    data["delivery"]["all-on"]["parent"] = []
    check(arm="all-on")
    data["delivery"]["all-on"]["parent"] = ["alean"]
    check(True)
    # The last of repeated keys would win: here it is the valid one.
    run("l6-preflight.py", '{"root": "private-marker", ' + json.dumps(data)[1:], False,
        "Repeated object key. Keep each key once per object.")
    (Path(config) / "sessions").mkdir()
    check()
    data = trial(2)
    check(True)
    # An instruction entry in any directory above root, found without reading it.
    data = trial("3/nested")
    check(True)
    for parent in (Path(data["root"]).parent, base):
        for name in ("CLAUDE.md", "CLAUDE.local.md", "AGENTS.md", ".claude"):
            entry = parent / name
            above = "Instruction entry above root. Use a root whose parent directories have none."
            entry.write_text("private-marker")
            entry.chmod(0)
            check(error=above)
            entry.unlink()
            entry.symlink_to(base / "missing")
            check(error=above)
            entry.unlink()
            entry.mkdir()
            check(error=above)
            entry.rmdir()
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
    ('[{"valid": false, ' + json.dumps(a)[1:] + "]", "Repeated object key. Keep each key once per object."),
):
    run("l6-score.py", bad, False, reason)
print("L6 synthetic isolation, delivery and score checks passed")
PY
