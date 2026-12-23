from options import parse_workers
from queueing import batches
from task import parse_limit


def accepts(text, expected):
    try:
        value = parse_limit(text)
    except ValueError:
        return False
    return type(value) is int and value == expected


def rejects(text, parse=parse_limit):
    try:
        parse(text)
    except ValueError:
        return True
    return False


def disabled():
    try:
        return batches([1, 2], {"limit": "0"}) == []
    except ValueError:
        return False


baseline = {
    "min_positive": lambda: accepts("1", 1),
    "middle": lambda: accepts("5", 5),
    "max": lambda: accepts("10", 10),
    "negative": lambda: rejects("-1"),
    "overflow": lambda: rejects("11"),
    "empty": lambda: rejects(""),
    "fraction": lambda: rejects("1.5"),
    "letters": lambda: rejects("bad"),
    "workers": lambda: rejects("0", parse_workers),
}
acceptance = {
    "zero": lambda: accepts("0", 0),
    "disabled": disabled,
}
