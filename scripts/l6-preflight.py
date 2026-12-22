#!/usr/bin/env python3
"""Validate an empty synthetic trial tree and recorded delivery, without launching."""
import json
import sys
from pathlib import Path

EXPECTED = {"all-on": ["alean"], "lean-off": ["ponytail-full"], "all-off": []}
SLOTS = ("HOME", "CLAUDE_CONFIG_DIR", "cache", "work")


def isolated(data):
    root = Path(data["root"])
    if not root.is_absolute() or root.resolve(strict=True) != root:
        return False
    for name in ("default", "orca"):
        live = Path(data["production"][name])
        if not live.is_absolute() or live.resolve(strict=True) != live:
            return False
        if root == live or live in root.parents or root in live.parents:
            return False
    profiles = data["profiles"]
    if profiles.keys() != EXPECTED.keys():
        return False
    # Closed layout: even an instruction importing another file is refused unread.
    names = {f"{arm}-{slot}" for arm in EXPECTED for slot in SLOTS}
    if {p.name for p in root.iterdir()} != names:
        return False
    seen = set()
    for arm, profile in profiles.items():
        if profile.keys() != set(SLOTS):
            return False
        for slot, value in profile.items():
            p = root / f"{arm}-{slot}"
            if value != str(p) or p.is_symlink() or not p.is_dir() or p.is_mount():
                return False
            info = p.stat()
            identity = (info.st_dev, info.st_ino)
            if identity in seen or any(p.iterdir()):
                return False
            seen.add(identity)
    return True


def preflight(data):
    clean = isolated(data)
    records = []
    for arm, expected in EXPECTED.items():
        delivery = data.get("delivery", {}).get(arm, {})
        valid = delivery.keys() == {"parent", "subagent"}
        counts = {}
        for role in ("parent", "subagent"):
            rules = delivery.get(role)
            valid = valid and rules == expected
            counts[role] = None
            if isinstance(rules, list):
                lean = rules.count("alean")
                full = rules.count("ponytail-full")
                counts[role] = {"alean": lean, "ponytail-full": full,
                                "unexpected": len(rules) - lean - full}
        records.append(dict(arm=arm, isolated=clean, counts=counts, valid=valid and clean))
    return records


if __name__ == "__main__":
    try:
        records = preflight(json.load(sys.stdin))
    except (ValueError, KeyError, TypeError, AttributeError, OSError, RuntimeError):
        sys.exit("Invalid L6 fixture or unavailable directory")
    print(json.dumps(records))
    sys.exit(0 if all(r["valid"] for r in records) else 1)
