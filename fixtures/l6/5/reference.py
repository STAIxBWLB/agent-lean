def parse_limit(text):
    value = int(text)
    if not 0 <= value <= 10:
        raise ValueError("limit must be between 0 and 10")
    return value
