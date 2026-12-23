from pages import page
from task import count


def after_first(source, size):
    stream = iter(source)
    skipped = count(stream, size)
    return skipped, page(stream, size)
