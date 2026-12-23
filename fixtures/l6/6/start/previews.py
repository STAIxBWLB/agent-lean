from task import count_lines


def summary(text):
    return {"lines": count_lines(text), "characters": len(text)}


def preview(text):
    return summary(text)["lines"]
