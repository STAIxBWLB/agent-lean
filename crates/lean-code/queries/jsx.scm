; A name with a small first letter or a hyphen is a tag of the page, not a component.
((jsx_opening_element name: (identifier) @call) (#match? @call "^[^a-z][^-]*$"))
((jsx_self_closing_element name: (identifier) @call) (#match? @call "^[^a-z][^-]*$"))
(jsx_opening_element name: (member_expression object: (_) @object property: (property_identifier) @recv))
(jsx_self_closing_element name: (member_expression object: (_) @object property: (property_identifier) @recv))
