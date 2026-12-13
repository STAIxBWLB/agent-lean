(function_declaration name: (identifier) @name) @fn
(generator_function_declaration name: (identifier) @name) @fn
(method_definition name: [(property_identifier) (private_property_identifier)] @name) @method
(new_expression constructor: (identifier) @call)
(new_expression constructor: (member_expression object: (_) @object property: [(property_identifier) (private_property_identifier)] @recv))
(call_expression function: (identifier) @call)
(call_expression function: (member_expression object: (_) @object property: [(property_identifier) (private_property_identifier)] @recv))
; `f.call(x)` and `f.apply(x, y)` call `f`.
((call_expression function: (member_expression object: (identifier) @call property: (property_identifier) @_by)) (#match? @_by "^(call|apply)$"))
(lexical_declaration (variable_declarator name: (identifier) @name value: [(arrow_function) (function_expression)]) @fn)
((program (lexical_declaration kind: "const" (variable_declarator name: (identifier) @name) @var)) (#match? @name "^[A-Z][A-Z0-9_]+$"))
((export_statement (lexical_declaration kind: "const" (variable_declarator name: (identifier) @name) @var)) (#match? @name "^[A-Z][A-Z0-9_]+$"))
