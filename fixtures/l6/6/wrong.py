def count_lines(text):
    return text.count("\n")


def report(text):
    return len(text.splitlines())


def preview(text):
    return count_lines(text)
