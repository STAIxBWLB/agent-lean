from policy import available, visible


def ordered(records, include):
    return sorted((r for r in records if include(r)), key=lambda r: r["id"])


def public(records):
    return ordered(records, visible)


def internal(records):
    return ordered(records, available)
