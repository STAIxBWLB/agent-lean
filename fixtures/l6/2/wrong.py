def read_row(row):
    if row.startswith('"'):
        first, rest = row[1:].split('",', 1)
        return [first, *rest.split(",")]
    return row.split(",")
