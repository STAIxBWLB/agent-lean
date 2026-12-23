from task import parse_limit


def parse_workers(text):
    value = int(text)
    if not 1 <= value <= 10:
        raise ValueError("workers must be between 1 and 10")
    return value


def options(settings):
    return {
        "workers": parse_workers(settings.get("workers", "1")),
        "limit": parse_limit(settings.get("limit", "10")),
    }
