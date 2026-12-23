def count_lines(text):
    return text.count("\n") + int(bool(text) and not text.endswith("\n"))
