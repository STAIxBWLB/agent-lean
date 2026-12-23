def parse_limit(text):
    value = int(text)
    if not 1 <= value <= 10:
        raise ValueError("limit must be between 1 and 10")
    return value
