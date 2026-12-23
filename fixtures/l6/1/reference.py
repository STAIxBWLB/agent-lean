from names import normalize


def lookup(records, key):
    return records.get(normalize(key))
