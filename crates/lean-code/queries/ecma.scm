(function_declaration name: (identifier) @name) @fn
(generator_function_declaration name: (identifier) @name) @fn
(method_definition name: [(property_identifier) (private_property_identifier)] @name) @method
(new_expression constructor: (identifier) @call)
(new_expression constructor: (member_expression property: [(property_identifier) (private_property_identifier)] @recv))
(new_expression constructor: (member_expression object: (this) property: [(property_identifier) (private_property_identifier)] @own))
(call_expression function: (identifier) @call)
(call_expression function: (member_expression property: [(property_identifier) (private_property_identifier)] @recv))
(call_expression function: (member_expression object: (this) property: [(property_identifier) (private_property_identifier)] @own))
(lexical_declaration (variable_declarator name: (identifier) @name value: [(arrow_function) (function_expression)]) @fn)
((program (lexical_declaration kind: "const" (variable_declarator name: (identifier) @name) @var)) (#match? @name "^[A-Z][A-Z0-9_]+$"))
((export_statement (lexical_declaration kind: "const" (variable_declarator name: (identifier) @name) @var)) (#match? @name "^[A-Z][A-Z0-9_]+$"))
