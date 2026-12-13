((jsx_opening_element name: (identifier) @call) (#match? @call "^[A-Z]"))
((jsx_self_closing_element name: (identifier) @call) (#match? @call "^[A-Z]"))
(jsx_opening_element name: (member_expression object: (_) @object property: (property_identifier) @recv))
(jsx_self_closing_element name: (member_expression object: (_) @object property: (property_identifier) @recv))
