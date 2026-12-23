#!/usr/bin/env python3
"""Reconcile recorded L6 attempts with a frozen schedule, retaining every cost."""
import json
import math
import sys

PRIMARY = ("all-on", "lean-off")
ARMS = (*PRIMARY, "all-off")
METRICS = ("success", "regressions", "unnecessary_lines", "unnecessary_dependencies",
           "changed_lines", "retries", "elapsed_s", "tokens", "uncached_input_tokens",
           "cache_read_tokens", "cache_write_tokens", "output_tokens", "billed_usd")
RUBRIC = ("reuse", "stdlib")


def unique(pairs):
    # json keeps the last of repeated keys, which would hide the first value.
    if len(dict(pairs)) != len(pairs):
        sys.exit("Repeated object key. Keep each key once per object.")
    return dict(pairs)


def block(row, where):
    if not isinstance(row, dict):
        sys.exit(f"{where} is not an object. Supply a case and repeat.")
    for field in ("case", "repeat"):
        if type(row.get(field)) is not int or row[field] <= 0:
            sys.exit(f"{where} invalid {field}. Use a positive integer.")
    return row["case"], row["repeat"]


def schedule(entries):
    if not isinstance(entries, list) or not entries:
        sys.exit("Missing schedule. Supply a nonempty array of planned blocks.")
    plan = {}
    for index, entry in enumerate(entries, 1):
        where = f"Block {index}"
        key = block(entry, where)
        if entry.keys() != {"case", "repeat", "order", "max_replacements"}:
            sys.exit(f"{where} invalid fields. Supply case, repeat, order and max_replacements.")
        if key in plan:
            sys.exit(f"{where} duplicate block. Schedule each case and repeat once.")
        order = entry["order"]
        if not isinstance(order, list) or len(order) != 3 or not all(a in order for a in ARMS):
            sys.exit(f"{where} invalid order. List each of the three arms once.")
        cap = entry["max_replacements"]
        if type(cap) is not int or cap < 0:
            sys.exit(f"{where} invalid max_replacements. Use a nonnegative integer.")
        plan[key] = entry
    return plan


def recorded(rows):
    if not isinstance(rows, list):
        sys.exit("Invalid attempts. Supply an array of recorded attempts.")
    attempts = {}
    for index, row in enumerate(rows, 1):
        where = f"Row {index}"
        key = block(row, where)
        required = ("case", "repeat", "arm", "round", "valid", "status")
        for field in required:
            if field not in row:
                sys.exit(f"{where} missing {field}. Add the required field.")
        if row.keys() - set(required) - set(METRICS[1:]) - set(RUBRIC) - {"confirmed_regression"}:
            sys.exit(f"{where} has unknown fields. Check names against docs/l6-evaluation.md.")
        if type(row["round"]) is not int or row["round"] < 0:
            sys.exit(f"{where} invalid round. Start at integer zero.")
        if row["arm"] not in ARMS:
            sys.exit(f"{where} invalid arm. Use all-on, lean-off or all-off.")
        identity = (*key, row["round"], row["arm"])
        if identity in attempts:
            sys.exit(f"{where} duplicate arm. Keep one row per case, repeat, round and arm.")
        if type(row["valid"]) is not bool:
            sys.exit(f"{where} requires a boolean for valid. Use true or false.")
        status = row["status"]
        if status not in ("passed", "failed", "interrupted", "infrastructure"):
            sys.exit(f"{where} invalid status. Use passed, failed, interrupted or infrastructure.")
        for field in RUBRIC:
            if row.get(field) not in (None, "met", "missed", "na"):
                sys.exit(f"{where} invalid {field}. Use met, missed, na or null.")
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
        if "confirmed_regression" in row:
            confirmed = row["confirmed_regression"]
            if type(confirmed) is not bool:
                sys.exit(f"{where} invalid confirmed_regression. Use true or false.")
            if values["regressions"] is not None and confirmed != bool(values["regressions"]):
                sys.exit(f"{where} contradictory regression evidence. Check the count and flag.")
        success = None
        if row["valid"] and status != "infrastructure":
            if status != "passed" or row.get("confirmed_regression"):
                success = 0
            elif values["regressions"] is not None:
                success = int(values["regressions"] == 0)
        attempts[identity] = dict(row, **values, success=success,
                                  reuse=row.get("reuse"), stdlib=row.get("stdlib"))
    return attempts


def difference(a, b):
    both_passed = a["success"] == b["success"] == 1
    delta = {}
    for k in METRICS:
        comparable = both_passed or k in ("success", "regressions")
        delta[k] = a[k] - b[k] if comparable and a[k] is not None and b[k] is not None else None
    return delta


def score(data):
    if not isinstance(data, dict) or data.keys() != {"schedule", "attempts"}:
        sys.exit("Invalid sheet. Supply an object with schedule and attempts.")
    plan = schedule(data["schedule"])
    attempts = recorded(data["attempts"])
    missing = []
    expected = set()
    differences = []
    for key, entry in plan.items():
        case, repeat = key
        gaps = []
        # Context cannot invalidate or replace the primary pair.
        for group in (PRIMARY, ("all-off",)):
            delta = None
            for number in range(entry["max_replacements"] + 1):
                rows = {}
                for arm in entry["order"]:
                    if arm not in group:
                        continue
                    identity = (*key, number, arm)
                    expected.add(identity)
                    if identity in attempts:
                        rows[arm] = attempts[identity]
                    else:
                        gaps.append(dict(case=case, repeat=repeat, round=number, arm=arm))
                if len(rows) != len(group):
                    break
                if any(not r["valid"] or r["status"] == "infrastructure" for r in rows.values()):
                    continue
                if group == PRIMARY:
                    delta = difference(rows["all-on"], rows["lean-off"])
                break
            if group == PRIMARY:
                differences.append(dict(case=case, repeat=repeat, round=number, delta=delta))

        missing.extend(sorted(gaps, key=lambda m: (m["round"], entry["order"].index(m["arm"]))))

    unscheduled = [dict(case=c, repeat=r, round=n, arm=a)
                   for c, r, n, a in attempts if (c, r, n, a) not in expected]
    return dict(attempts=list(attempts.values()), missing=missing, unscheduled=unscheduled,
                differences=differences)


if __name__ == "__main__":
    try:
        print(json.dumps(score(json.load(sys.stdin, object_pairs_hook=unique)), allow_nan=False))
    except (ValueError, RecursionError):
        sys.exit("Invalid JSON. Supply a well-formed schedule and attempts object.")
    except OverflowError:
        sys.exit("Metric overflow. Reduce numeric magnitudes before comparing attempts.")
