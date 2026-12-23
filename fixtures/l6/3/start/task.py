from policy import available, visible


def public(records):
    return [r for r in records if visible(r)]


def internal(records):
    return [r for r in records if available(r)]
