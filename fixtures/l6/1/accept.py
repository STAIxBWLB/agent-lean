from directory import missing, resolve
from task import lookup

entries = [("A", 0), ("Straße", 7)]
baseline = {
    "zero_value": lambda: lookup({"a": 0}, "a") == 0,
    "absent": lambda: lookup({}, "missing") is None,
    "missing_list": lambda: missing(entries, ["a", "b"]) == ["b"],
}
acceptance = {
    "padded": lambda: lookup({"a": 0}, " A ") == 0,
    "equivalent": lambda: resolve(entries, ["Straße"]) == [7],
    "unknown": lambda: lookup({"a": 0}, " missing ") is None,
}
