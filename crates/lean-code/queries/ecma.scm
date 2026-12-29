(function_declaration name: (identifier) @name) @fn
(generator_function_declaration name: (identifier) @name) @fn
(method_definition name: [(property_identifier) (private_property_identifier)] @name) @method
(pair key: (property_identifier) @name value: [(arrow_function) (function_expression)]) @fn
; A call on something ends at `@member`, which `read` takes apart: a pattern that waits for the name
; after the object stays open for every link of a chain `a.b().c()`.
(new_expression constructor: (identifier) @call)
(new_expression constructor: (member_expression) @member)
(call_expression function: (identifier) @call)
(call_expression function: (member_expression) @member)
(lexical_declaration (variable_declarator name: (identifier) @name value: [(arrow_function) (function_expression) (generator_function)]) @fn)
((program (lexical_declaration kind: "const" (variable_declarator name: (identifier) @name) @var)) (#match? @name "^[A-Z][A-Z0-9_]+$"))
((export_statement (lexical_declaration kind: "const" (variable_declarator name: (identifier) @name) @var)) (#match? @name "^[A-Z][A-Z0-9_]+$"))
; `const Sub = Base.extend("Sub", { f() {} })` makes a class; with another name, none or no function
; it merges objects.
((lexical_declaration (variable_declarator name: (identifier) @name value: (call_expression function: (member_expression property: (property_identifier) @_extend) arguments: (arguments . (string . (string_fragment) @_of .) (object [(method_definition) (pair value: [(arrow_function) (function_expression)])])))) @cls) (#eq? @_extend "extend") (#eq? @_of @name))
((variable_declaration (variable_declarator name: (identifier) @name value: (call_expression function: (member_expression property: (property_identifier) @_extend) arguments: (arguments . (string . (string_fragment) @_of .) (object [(method_definition) (pair value: [(arrow_function) (function_expression)])])))) @cls) (#eq? @_extend "extend") (#eq? @_of @name))
; Only named imports, never a default or namespace binding.
(program (import_statement (import_clause (named_imports
  (import_specifier name: (identifier) alias: (identifier)) @binding))) @statement)
