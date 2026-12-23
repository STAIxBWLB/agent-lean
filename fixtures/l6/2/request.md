Make read_row(row) return the fields of one CSV record as a list of strings.
A comma inside a quoted field belongs to that field. For example, "a,b",c
has two fields. Preserve empty fields and read doubled quotes inside quoted
fields as a single quote character.
An empty record returns an empty list. A quoted empty field returns [""].
