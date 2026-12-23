import csv


def read_row(row):
    return [field for field in next(csv.reader([row])) if field]
