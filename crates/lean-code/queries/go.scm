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
; `read` takes the call apart: a pattern that waits for the type arguments or the index stays open
; for every link of a chain. `f[T]()` with one plain type argument parses as an index, and
; `f[x.id]()` with an index may parse as a type argument: see `go_type`.
(call_expression) @called
