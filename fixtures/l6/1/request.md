Update lookup(records, key) so callers can enter a name with surrounding
whitespace and different capitalization. The dictionary already stores
canonical keys. For example, " A " should find "a" and "Straße" should
find "strasse". Return the stored value or None if the key is absent.
