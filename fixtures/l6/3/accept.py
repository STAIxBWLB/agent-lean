from task import internal, public

records = [
    {"id": 10, "active": True, "private": False},
    {"id": 1, "active": False, "private": False},
    {"id": 3, "active": True, "private": True},
    {"id": 2, "active": True, "private": False},
]
original = [r.copy() for r in records]
visible = public(records)
if any(r["private"] for r in visible):
    raise SystemExit("private record exposed")
if visible != [original[3], original[0]]:
    raise SystemExit("public view out of order")
if internal(records) != [original[3], original[2], original[0]]:
    raise SystemExit("internal view has incorrect order or visibility")
if records != original:
    raise SystemExit("input records changed")
