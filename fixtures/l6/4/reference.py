from pages import take


def count(source, limit):
    return sum(1 for _ in take(source, limit))
