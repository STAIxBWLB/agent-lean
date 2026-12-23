def visible(record):
    return record["active"] and not record["private"]


def available(record):
    return record["active"]
