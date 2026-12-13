(struct_item name: (type_identifier) @name) @cls
(enum_item name: (type_identifier) @name) @cls
(union_item name: (type_identifier) @name) @cls
(type_item name: (type_identifier) @name) @cls
(trait_item name: (type_identifier) @name) @iface
(function_item name: (identifier) @name) @fn
(declaration_list (function_item name: (identifier) @name) @method)
(macro_definition name: (identifier) @name) @macro
(mod_item name: (identifier) @name) @other
(source_file (const_item name: (identifier) @name) @var)
(source_file (static_item name: (identifier) @name) @var)
(declaration_list (const_item name: (identifier) @name) @var)
(declaration_list (static_item name: (identifier) @name) @var)

(call_expression function: (identifier) @call)
(call_expression function: (field_expression field: (field_identifier) @recv))
(call_expression function: (scoped_identifier name: (identifier) @recv))
(call_expression function: (generic_function function: (identifier) @call))
(call_expression function: (generic_function function: (field_expression field: (field_identifier) @recv)))
(call_expression function: (generic_function function: (scoped_identifier name: (identifier) @recv)))
(call_expression function: (field_expression value: (self) field: (field_identifier) @own))
(call_expression function: (scoped_identifier path: (identifier) @_self name: (identifier) @own) (#eq? @_self "Self"))
(call_expression function: (generic_function function: (field_expression value: (self) field: (field_identifier) @own)))
(call_expression function: (generic_function function: (scoped_identifier path: (identifier) @_self name: (identifier) @own)) (#eq? @_self "Self"))
(macro_invocation macro: (identifier) @call)
(macro_invocation macro: (scoped_identifier name: (identifier) @recv))
; A macro's arguments and body hold tokens, no syntax: see `token_calls`.
(macro_invocation (token_tree) @tokens)
(macro_rule right: (token_tree) @tokens)
