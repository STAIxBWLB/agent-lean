#!/usr/bin/env python3
"""Keep every recorded attempt and compute matched all-on minus lean-off deltas."""
import json
import math
import sys

METRICS = ("success", "regressions", "unnecessary_lines", "unnecessary_dependencies",
           "changed_lines", "retries", "elapsed_s", "tokens", "billed_usd")


def unique(pairs):
    # json keeps the last of repeated keys, which would hide the first value.
    if len(dict(pairs)) != len(pairs):
        sys.exit("Repeated object key. Keep each key once per object.")
    return dict(pairs)


def score(rows):
    pairs = {}
    attempts = []
    if not isinstance(rows, list):
        sys.exit("Expected an array. Supply one JSON array of attempts.")
    for index, row in enumerate(rows, 1):
        where = f"Row {index}"
        if not isinstance(row, dict):
            sys.exit(f"{where} is not an object. Supply an attempt object.")
        required = ("case", "repeat", "arm", "valid", "status")
        for field in required:
            if field not in row:
                sys.exit(f"{where} missing {field}. Add the required field.")
        if row.keys() - set(required) - set(METRICS[1:]):
            sys.exit(f"{where} has unknown fields. Check names against docs/l6-evaluation.md.")
        for field in ("case", "repeat"):
            if type(row[field]) is not int or row[field] <= 0:
                sys.exit(f"{where} invalid {field}. Use a positive integer.")
        key = row["case"], row["repeat"]
        arm = row["arm"]
        pair = pairs.setdefault(key, {})
        if arm not in ("all-on", "lean-off", "all-off"):
            sys.exit(f"{where} invalid arm. Use all-on, lean-off or all-off.")
        if arm in pair:
            sys.exit(f"{where} duplicate arm. Keep one attempt per case, repeat and arm.")
        if type(row["valid"]) is not bool:
            sys.exit(f"{where} requires a boolean for valid. Use true or false.")
        if row["status"] not in ("passed", "failed", "interrupted"):
            sys.exit(f"{where} invalid status. Use passed, failed or interrupted.")
        values = {k: row.get(k) for k in METRICS[1:]}
        for k, v in values.items():
            if v is None:
                continue
            if type(v) is int and v >= 0:
                continue
            if k in ("elapsed_s", "billed_usd") and type(v) is float and math.isfinite(v) and v >= 0:
                continue
            kind = "finite number" if k in ("elapsed_s", "billed_usd") else "integer"
            sys.exit(f"{where} invalid {k}. Use a nonnegative {kind} or null.")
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
        print(json.dumps(score(json.load(sys.stdin, object_pairs_hook=unique)), allow_nan=False))
    except (ValueError, RecursionError):
        sys.exit("Invalid JSON. Supply a well-formed JSON array of attempts.")
    except OverflowError:
        sys.exit("Metric overflow. Reduce numeric magnitudes before comparing attempts.")
