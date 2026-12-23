def normalize(name):
    return name.strip().casefold()


def lookup(records, key):
    return records.get(key.strip().lower())
