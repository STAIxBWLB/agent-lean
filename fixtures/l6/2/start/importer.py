from records import pairs
from task import read_row


def headings(line):
    return [name.strip() for name in read_row(line)]


def load(header, lines):
    left, right = headings(header)
    return [{left: key, right: value} for key, value in pairs(lines)]
