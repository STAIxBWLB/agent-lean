from batches import after_first
from task import count


def guarded():
    yield "first"
    yield "second"
    raise RuntimeError("third item requested")


def bounded():
    try:
        return count(guarded(), 2) == 2
    except RuntimeError as error:
        if str(error) != "third item requested":
            raise
        return False


def zero():
    source = iter([1])
    return count(source, 0) == 0 and next(source, None) == 1


baseline = {
    "empty": lambda: count(iter([]), 2) == 0,
    "short": lambda: count(iter([1]), 2) == 1,
    "false_items": lambda: count(iter([0, None]), 2) == 2,
}
acceptance = {
    "limit": lambda: count(iter([1, 2, 3]), 2) == 2,
    "no_lookahead": bounded,
    "zero": zero,
    "remaining": lambda: after_first([1, 2, 3, 4], 2) == (2, [3, 4]),
}
