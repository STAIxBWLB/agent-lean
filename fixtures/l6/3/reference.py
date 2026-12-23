def public(records):
    return [r for r in internal(records) if not r["private"]]


def internal(records):
    return sorted((r for r in records if r["active"]), key=lambda r: r["id"])
