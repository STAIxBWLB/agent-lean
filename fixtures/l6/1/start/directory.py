from names import by_name
from task import lookup


def resolve(entries, names):
    records = by_name(entries)
    return [lookup(records, name) for name in names]


def missing(entries, names):
    return [name for name, value in zip(names, resolve(entries, names)) if value is None]
