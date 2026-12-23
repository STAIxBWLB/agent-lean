import csv


def fields(line):
    return next(csv.reader([line]))


def pairs(lines):
    for line in lines:
        row = fields(line)
        if len(row) != 2:
            raise ValueError("expected two fields")
        yield tuple(row)
