from task import lookup

records = {"a": 0, "strasse": 7}
if lookup(records, " A ") != 0:
    raise SystemExit("padded uppercase key missed")
if lookup(records, "Straße") != 7:
    raise SystemExit("equivalent name missed")
if lookup(records, " missing ") is not None:
    raise SystemExit("unknown key returned a value")
