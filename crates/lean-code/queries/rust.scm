(struct_item name: (type_identifier) @name) @cls
(enum_item name: (type_identifier) @name) @cls
(union_item name: (type_identifier) @name) @cls
(type_item name: (type_identifier) @name) @cls
(trait_item name: (type_identifier) @name) @iface
(function_item name: (identifier) @name) @fn
(declaration_list (function_item name: (identifier) @name) @method)
; An extern block also has signatures in a declaration list.
(trait_item body: (declaration_list (function_signature_item name: (identifier) @name) @method))
(macro_definition name: (identifier) @name) @macro
(mod_item name: (identifier) @name) @other
(source_file (const_item name: (identifier) @name) @var)
(source_file (static_item name: (identifier) @name) @var)
(declaration_list (const_item name: (identifier) @name) @var)
(declaration_list (static_item name: (identifier) @name) @var)

; Groups nest. The reader checks the outermost item for a file-scope use.
(use_as_clause) @binding

(call_expression function: (identifier) @call)
; `read` takes `@member` apart: see ecma.scm. In `Self::f()` and `<Self as T>::f()` the path is the
; object, in `self::f()` a module.
(call_expression function: [(field_expression) (scoped_identifier)] @member)
(call_expression function: (generic_function function: (identifier) @call))
(call_expression function: (generic_function function: [(field_expression) (scoped_identifier)] @member))
; `Some(_)` is a pattern: in a macro, or before the `=` of an assignment.
(call_expression function: [(identifier) @made (scoped_identifier name: (identifier) @made)] arguments: (arguments) @given)
(assignment_expression left: (_) @assignee)
(macro_invocation macro: (identifier) @call)
(macro_invocation macro: (scoped_identifier name: (identifier) @recv) @scoped)
; A macro's arguments and body hold tokens, no syntax: `read` reads them as texts of their own.
(macro_invocation macro: (_) @of (token_tree) @tokens)
(macro_rule right: (token_tree) @tokens)
(macro_definition name: (identifier) @rule (macro_rule left: (_) @matcher))
