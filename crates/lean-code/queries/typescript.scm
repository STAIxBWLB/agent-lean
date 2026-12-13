(class_declaration name: (type_identifier) @name) @cls
(abstract_class_declaration name: (type_identifier) @name) @cls
(enum_declaration name: (identifier) @name) @cls
(interface_declaration name: (type_identifier) @name) @iface
(type_alias_declaration name: (type_identifier) @name) @struct
(function_signature name: (identifier) @name) @fn
(method_signature name: [(property_identifier) (private_property_identifier)] @name) @method
(abstract_method_signature name: (property_identifier) @name) @method
(public_field_definition name: [(property_identifier) (private_property_identifier)] @name value: [(arrow_function) (function_expression)]) @method
(lexical_declaration (variable_declarator name: (identifier) @name value: [(as_expression . (parenthesized_expression [(arrow_function) (function_expression)])) (satisfies_expression . (parenthesized_expression [(arrow_function) (function_expression)]))]) @fn)
