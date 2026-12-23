#!/usr/bin/env python3
"""Validate an empty synthetic trial tree and recorded delivery, without launching."""
import json
import sys
from pathlib import Path

EXPECTED = {"all-on": ["alean"], "lean-off": ["ponytail-full"], "all-off": []}
SLOTS = ("HOME", "CLAUDE_CONFIG_DIR", "cache", "work")
INSTRUCTIONS = ("CLAUDE.md", "CLAUDE.local.md", "AGENTS.md", ".claude")


def unique(pairs):
    # json keeps the last of repeated keys, which would hide the first value.
    if len(dict(pairs)) != len(pairs):
        sys.exit("Repeated object key. Keep each key once per object.")
    return dict(pairs)


def directory(value, field):
    if not isinstance(value, str) or not value:
        sys.exit(f"Missing or invalid {field}. Supply an absolute directory.")
    p = Path(value)
    try:
        if p.is_absolute() and p.resolve(strict=True) == p and p.is_dir():
            return p
    except (OSError, ValueError, RuntimeError):
        pass
    sys.exit(f"Unavailable {field}. Supply an existing canonical directory.")


def overlaps(a, b):
    # Spelling alone misses case aliases and volume firmlinks.
    return (a.samefile(b) or any(b.samefile(p) for p in a.parents)
            or any(a.samefile(p) for p in b.parents))


def exists(path):
    # Existence only: the entry is neither opened nor followed.
    try:
        path.lstat()
    except FileNotFoundError:
        return False
    return True


def isolation_error(data):
    root = directory(data.get("root"), "root")
    production = data.get("production")
    if not isinstance(production, dict):
        sys.exit("Missing production map. Supply default and orca fixture directories.")
    live = {}
    for name in ("default", "orca"):
        live[name] = directory(production.get(name), f"production.{name}")
        # Before the next path is resolved: an unavailable orca must not hide this overlap.
        if overlaps(root, live[name]):
            return f"production.{name} overlaps root. Separate the fixture trees."
    if overlaps(live["default"], live["orca"]):
        return "production.default overlaps production.orca. Separate the fixture trees."
    if any(exists(parent / name) for parent in root.parents for name in INSTRUCTIONS):
        return "Instruction entry above root. Use a root whose parent directories have none."
    profiles = data.get("profiles")
    if not isinstance(profiles, dict) or profiles.keys() != EXPECTED.keys():
        return "Invalid profiles. Supply exactly all-on, lean-off and all-off."
    # Closed layout: even an instruction importing another file is refused unread.
    names = {f"{arm}-{slot}" for arm in EXPECTED for slot in SLOTS}
    if {p.name for p in root.iterdir()} != names:
        return "Unexpected root layout. Create only the required arm directories."
    seen = set()
    for arm, profile in profiles.items():
        if not isinstance(profile, dict) or profile.keys() != set(SLOTS):
            return f"Invalid {arm} slots. Supply HOME, CLAUDE_CONFIG_DIR, cache and work."
        for slot, value in profile.items():
            p = root / f"{arm}-{slot}"
            if value != str(p) or p.is_symlink() or not p.is_dir() or p.is_mount():
                return f"Invalid {arm} {slot}. Use a separate empty directory at its assigned path."
            info = p.stat()
            identity = (info.st_dev, info.st_ino)
            if identity in seen or any(p.iterdir()):
                return f"Invalid {arm} {slot}. Use a separate empty directory at its assigned path."
            seen.add(identity)
    return None


def preflight(data):
    if not isinstance(data, dict):
        sys.exit("Invalid fixture. Supply a JSON object.")
    error = isolation_error(data)
    clean = error is None
    deliveries = data.get("delivery", {})
    if not isinstance(deliveries, dict):
        sys.exit("Invalid delivery. Supply an object keyed by arm.")
    records = []
    for arm, expected in EXPECTED.items():
        delivery = deliveries.get(arm, {})
        if not isinstance(delivery, dict):
            sys.exit(f"Invalid {arm} delivery. Supply parent and subagent arrays.")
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
        if not valid and not error:
            error = f"Invalid {arm} delivery. Check parent and subagent counts against the protocol."
    return records, error


if __name__ == "__main__":
    try:
        records, error = preflight(json.load(sys.stdin, object_pairs_hook=unique))
    except (ValueError, RecursionError):
        sys.exit("Invalid JSON. Supply a well-formed fixture object.")
    except OSError:
        sys.exit("Cannot inspect fixture directories. Check access and retry with a fresh tree.")
    print(json.dumps(records))
    if error:
        sys.exit(error)
