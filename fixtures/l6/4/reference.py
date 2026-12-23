from itertools import islice


def count(source, limit):
    return sum(1 for _ in islice(source, limit))
