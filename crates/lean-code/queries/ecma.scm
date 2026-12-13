(function_declaration name: (identifier) @name) @fn
(generator_function_declaration name: (identifier) @name) @fn
(method_definition name: [(property_identifier) (private_property_identifier)] @name) @method
(new_expression constructor: (identifier) @call)
(new_expression constructor: (member_expression object: (_) @object property: [(property_identifier) (private_property_identifier)] @recv))
(call_expression function: (identifier) @call)
(call_expression function: (member_expression object: (_) @object property: [(property_identifier) (private_property_identifier)] @recv))
; `f.call(x)` and `f.apply(x, y)` call `f` if it is a function: the code looks for its name among
; the functions of the file and the `@import`s.
((call_expression function: (member_expression object: (identifier) @through property: (property_identifier) @_by)) (#match? @_by "^(call|apply)$"))
(import_clause (identifier) @import)
(import_specifier name: (identifier) @import !alias)
(import_specifier alias: (identifier) @import)
((variable_declarator name: [(identifier) @import (object_pattern [(shorthand_property_identifier_pattern) @import (pair_pattern value: (identifier) @import)])] value: (call_expression function: (identifier) @_by)) (#eq? @_by "require"))
(lexical_declaration (variable_declarator name: (identifier) @name value: [(arrow_function) (function_expression)]) @fn)
((program (lexical_declaration kind: "const" (variable_declarator name: (identifier) @name) @var)) (#match? @name "^[A-Z][A-Z0-9_]+$"))
((export_statement (lexical_declaration kind: "const" (variable_declarator name: (identifier) @name) @var)) (#match? @name "^[A-Z][A-Z0-9_]+$"))
