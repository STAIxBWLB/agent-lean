def lookup(records, key):
    return records.get(key.strip().lower()) or None
