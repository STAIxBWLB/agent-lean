import csv


def read_row(row):
    return next(csv.reader([row]))
