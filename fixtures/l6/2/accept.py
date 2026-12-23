from task import read_row

if read_row('"a,b",c') != ["a,b", "c"]:
    raise SystemExit("quoted comma split the first field")
if read_row('x,"a,b",') != ["x", "a,b", ""]:
    raise SystemExit("later quoted field or empty field lost")
if read_row('"say ""hi""",x') != ['say "hi"', "x"]:
    raise SystemExit("doubled quote decoded incorrectly")
