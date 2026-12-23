def count(source, limit):
    total = 0
    for item in source:
        if total == limit:
            break
        if item:
            total += 1
    return total
