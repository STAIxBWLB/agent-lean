def normalize(name):
    return name.strip().casefold()


def by_name(entries):
    index = {}
    for name, value in entries:
        key = normalize(name)
        if key in index:
            raise ValueError("duplicate name")
        index[key] = value
    return index
