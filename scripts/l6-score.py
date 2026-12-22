#!/usr/bin/env python3
"""Keep every recorded attempt and compute matched all-on minus lean-off deltas."""
import json
import math
import sys

METRICS = ("success", "regressions", "unnecessary_lines", "unnecessary_dependencies",
           "changed_lines", "retries", "elapsed_s", "tokens", "billed_usd")


def score(rows):
    pairs = {}
    attempts = []
    for row in rows:
        key = row["case"], row["repeat"]
        arm = row["arm"]
        pair = pairs.setdefault(key, {})
        if (not all(type(i) is int and i > 0 for i in key)
                or arm not in ("all-on", "lean-off", "all-off") or arm in pair
                or type(row["valid"]) is not bool
                or row["status"] not in ("passed", "failed", "interrupted")):
            raise ValueError
        values = {k: row.get(k) for k in METRICS[1:]}
        for k, v in values.items():
            if v is None:
                continue
            if type(v) is int and v >= 0:
                continue
            if k in ("elapsed_s", "billed_usd") and type(v) is float and math.isfinite(v) and v >= 0:
                continue
            raise ValueError
        values["success"] = int(row["status"] == "passed" and values["regressions"] == 0)
        if row["status"] == "passed" and values["regressions"] is None:
            values["success"] = None
        pair[arm] = values if row["valid"] else None
        attempts.append(dict(case=key[0], repeat=key[1], arm=arm, valid=row["valid"],
                             status=row["status"], **values))

    differences = []
    for (case, repeat), pair in pairs.items():
        a, b = pair.get("all-on"), pair.get("lean-off")
        delta = None
        if a and b:
            delta = {k: None if a[k] is None or b[k] is None else a[k] - b[k]
                     for k in METRICS}
        differences.append(dict(case=case, repeat=repeat, delta=delta))
    return dict(attempts=attempts, differences=differences)


if __name__ == "__main__":
    try:
        print(json.dumps(score(json.load(sys.stdin)), allow_nan=False))
    except (ValueError, KeyError, TypeError, AttributeError, OverflowError):
        sys.exit("Invalid L6 outcomes")
