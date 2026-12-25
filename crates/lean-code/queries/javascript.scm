; The engine is the reference, not the grammar's tags.scm: `require` is a call like any other,
; and `x.prototype.a = function b() {}` defines only `b`.
(class_declaration name: (identifier) @name) @cls
(field_definition property: [(property_identifier) (private_property_identifier)] @name value: [(arrow_function) (function_expression)]) @method
(variable_declaration (variable_declarator name: (identifier) @name value: [(arrow_function) (function_expression) (generator_function)]) @fn)
((program (variable_declaration (variable_declarator name: (identifier) @name) @var)) (#match? @name "^[A-Z][A-Z0-9_]+$"))
((export_statement (variable_declaration (variable_declarator name: (identifier) @name) @var)) (#match? @name "^[A-Z][A-Z0-9_]+$"))
((assignment_expression left: (member_expression object: (identifier) @_exports property: (property_identifier) @name) right: [(arrow_function) (function_expression !name)]) @fn (#eq? @_exports "exports"))
((assignment_expression left: (member_expression object: (member_expression object: (identifier) @_module property: (property_identifier) @_exports) property: (property_identifier) @name) right: [(arrow_function) (function_expression !name)]) @fn (#eq? @_module "module") (#eq? @_exports "exports"))
; The engine names this one after the file.
((assignment_expression left: (member_expression object: (identifier) @_module property: (property_identifier) @name) right: [(arrow_function) (function_expression !name)]) @fn (#eq? @_module "module") (#eq? @name "exports"))
((assignment_expression left: (member_expression object: (member_expression property: (property_identifier) @_prototype) property: (property_identifier) @name) right: [(arrow_function) (function_expression !name)]) @method (#eq? @_prototype "prototype"))
(pair key: (property_identifier) @name value: [(arrow_function) (function_expression)]) @fn
(function_expression name: (identifier) @name) @fn
(class name: (identifier) @name) @cls
