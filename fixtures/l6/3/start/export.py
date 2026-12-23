from task import internal, public


def ids(records, staff=False):
    view = internal if staff else public
    return [r["id"] for r in view(records)]


def first_page(records, size, staff=False):
    return ids(records, staff)[:size]
