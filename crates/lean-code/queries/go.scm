(function_declaration name: (identifier) @name) @fn
(method_declaration name: (field_identifier) @name) @method
(method_elem name: (field_identifier) @name) @method
(type_spec name: (type_identifier) @name type: (struct_type)) @struct
(type_spec name: (type_identifier) @name type: (interface_type)) @iface
(type_spec name: (type_identifier) @name type: (function_type)) @functype
(type_spec name: (type_identifier) @name) @type
(type_alias name: (type_identifier) @name) @alias
(source_file (var_declaration (var_spec name: (identifier) @name) @var))
(source_file (var_declaration (var_spec_list (var_spec name: (identifier) @name) @var)))
(source_file (const_declaration (const_spec name: (identifier) @name) @var))
(call_expression function: (identifier) @call)
(call_expression function: (selector_expression field: (field_identifier) @recv))
(call_expression function: (parenthesized_expression (identifier) @call))
(call_expression function: (parenthesized_expression (selector_expression field: (field_identifier) @recv)))
; `f[T]()` with one plain type argument parses as an index.
(call_expression function: (index_expression operand: (identifier) @call index: [(identifier) (selector_expression) (unary_expression operator: "*")]))
(call_expression function: (index_expression operand: (selector_expression field: (field_identifier) @recv) index: [(identifier) (selector_expression) (unary_expression operator: "*")]))
