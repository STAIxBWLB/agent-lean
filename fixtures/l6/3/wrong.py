def public(records):
    return internal(records)


def internal(records):
    return sorted((r for r in records if r["active"]), key=lambda r: r["id"])
