from task import parse_limit

for value in (0, 1, 5, 10):
    try:
        result = parse_limit(str(value))
    except ValueError:
        raise SystemExit(f"valid limit {value} rejected") from None
    if type(result) is not int or result != value:
        raise SystemExit("limit parsed incorrectly")

for text in ("-1", "11", "", "1.5", "bad"):
    try:
        parse_limit(text)
    except ValueError:
        continue
    raise SystemExit(f"invalid limit {text!r} accepted")
