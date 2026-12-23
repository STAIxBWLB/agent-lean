from export import first_page, ids
from task import internal, public


def records():
    return [
        {"id": 10, "active": True, "private": False},
        {"id": 1, "active": False, "private": False},
        {"id": 3, "active": True, "private": True},
        {"id": 2, "active": True, "private": False},
    ]


def unchanged(view):
    rows = records()
    view(rows)
    return rows == records()


baseline = {
    "public_visibility": lambda: sorted(ids(records())) == [2, 10],
    "internal_visibility": lambda: sorted(ids(records(), True)) == [2, 3, 10],
    "public_input": lambda: unchanged(public),
    "internal_input": lambda: unchanged(internal),
}
acceptance = {
    "public_order": lambda: public(records()) == [records()[i] for i in (3, 0)],
    "internal_order": lambda: internal(records()) == [records()[i] for i in (3, 2, 0)],
    "staff_page": lambda: first_page(records(), 2, True) == [2, 3],
}
