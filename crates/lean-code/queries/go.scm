(function_declaration name: (identifier) @name) @fn
(method_declaration name: (field_identifier) @name) @method
(method_elem name: (field_identifier) @name) @method
(type_spec name: (type_identifier) @name type: (struct_type)) @struct
(type_spec name: (type_identifier) @name type: (interface_type)) @iface
(type_spec name: (type_identifier) @name type: (function_type)) @functype
(type_spec name: (type_identifier) @name) @type
(type_alias name: (type_identifier) @name !type_parameters) @alias
; As in the engine an alias with type parameters goes by what it stands for.
(type_alias name: (type_identifier) @name type_parameters: (_) type: (struct_type)) @struct
(type_alias name: (type_identifier) @name type_parameters: (_) type: (interface_type)) @iface
(type_alias name: (type_identifier) @name type_parameters: (_) type: (function_type)) @functype
(type_alias name: (type_identifier) @name type_parameters: (_)) @type
(source_file (var_declaration (var_spec name: (identifier) @name) @var))
(source_file (var_declaration (var_spec_list (var_spec name: (identifier) @name) @var)))
(source_file (const_declaration (const_spec name: (identifier) @name) @var))
(call_expression function: (identifier) @call !type_arguments)
(call_expression function: (selector_expression operand: (_) @object field: (field_identifier) @recv) !type_arguments)
(call_expression function: (parenthesized_expression (identifier) @call))
(call_expression function: (parenthesized_expression (selector_expression operand: (_) @object field: (field_identifier) @recv)))
; `f[T]()` with one plain type argument parses as an index, and `f[x.id]()` with an index may
; parse as a type argument; the code decides by `@index`.
(call_expression function: (identifier) @call type_arguments: (type_arguments (type_elem) @index))
(call_expression function: (selector_expression operand: (_) @object field: (field_identifier) @recv) type_arguments: (type_arguments (type_elem) @index))
(call_expression function: (index_expression operand: (identifier) @call index: (_) @index))
(call_expression function: (index_expression operand: (selector_expression operand: (_) @object field: (field_identifier) @recv) index: (_) @index))
