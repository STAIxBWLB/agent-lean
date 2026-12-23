def public(records):
    return [r for r in records if r["active"] and not r["private"]]


def internal(records):
    return [r for r in records if r["active"]]
