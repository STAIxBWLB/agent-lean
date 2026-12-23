from itertools import islice


def take(source, size):
    return islice(source, size)


def page(source, size):
    return list(take(source, size))
