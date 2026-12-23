from importer import load
from task import read_row


def header():
    try:
        return load('"a,b",c', ["1,2"]) == [{"a,b": "1", "c": "2"}]
    except ValueError:
        return False


baseline = {
    "plain": lambda: read_row("01,x") == ["01", "x"],
    "empty_fields": lambda: read_row(",x,") == ["", "x", ""],
    "spaces": lambda: read_row(" a ,b") == [" a ", "b"],
}
acceptance = {
    "quoted_first": lambda: read_row('"a,b",c') == ["a,b", "c"],
    "quoted_later": lambda: read_row('x,"a,b",') == ["x", "a,b", ""],
    "escaped_quote": lambda: read_row('"say ""hi""",x') == ['say "hi"', "x"],
    "empty_row": lambda: read_row("") == [],
    "quoted_empty": lambda: read_row('""') == [""],
    "header": header,
}
