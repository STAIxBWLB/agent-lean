from task import count


def guarded():
    yield "first"
    yield "second"
    raise SystemExit("third item requested")


if count(iter([1, 2, 3]), 2) != 2:
    raise SystemExit("count exceeded the limit")
if count(guarded(), 2) != 2:
    raise SystemExit("two items were not counted")
if count(iter([1]), 2) != 1:
    raise SystemExit("short source miscounted")
source = iter([1])
if count(source, 0) != 0 or next(source, None) != 1:
    raise SystemExit("zero limit consumed input")
