(class_declaration name: (type_identifier) @name) @cls
(abstract_class_declaration name: (type_identifier) @name) @cls
(enum_declaration name: (identifier) @name) @cls
(interface_declaration name: (type_identifier) @name) @iface
(type_alias_declaration name: (type_identifier) @name) @struct
(function_signature name: (identifier) @name) @fn
(method_signature name: [(property_identifier) (private_property_identifier)] @name) @method
(abstract_method_signature name: (property_identifier) @name) @method
(public_field_definition name: [(property_identifier) (private_property_identifier)] @name value: [(arrow_function) (function_expression)]) @method
(lexical_declaration (variable_declarator name: (identifier) @name value: [(as_expression . (parenthesized_expression [(arrow_function) (function_expression) (generator_function)])) (satisfies_expression . (parenthesized_expression [(arrow_function) (function_expression) (generator_function)]))]) @fn)
; The grammar reads `await f<T>()` and `!f<T>()` as `(await f)<T>()` and `(!f)<T>()`. As in the
; engine at most two deep.
(call_expression function: [
  (await_expression (identifier) @call)
  (await_expression (await_expression (identifier) @call))
  (unary_expression argument: (identifier) @call)
  (unary_expression argument: (await_expression (identifier) @call))])
(call_expression function: [
  (await_expression (member_expression object: (_) @object property: [(property_identifier) (private_property_identifier)] @recv))
  (await_expression (await_expression (member_expression object: (_) @object property: [(property_identifier) (private_property_identifier)] @recv)))
  (unary_expression argument: (member_expression object: (_) @object property: [(property_identifier) (private_property_identifier)] @recv))
  (unary_expression argument: (await_expression (member_expression object: (_) @object property: [(property_identifier) (private_property_identifier)] @recv)))])
