(class_definition name: (identifier) @name) @cls
(function_definition name: (identifier) @name) @fn
(call function: (identifier) @call)
(call function: (attribute object: (_) @object attribute: (identifier) @recv))
; `raise X` makes an `X` as `raise X()` does, unless `X` is a value: see `Bindings`.
(raise_statement . (identifier) @call) @raise
(raise_statement . (attribute object: (identifier) @object attribute: (identifier) @recv)) @raise
; Which assignments count depends on where they stand: see `python_assignment`.
(assignment left: (identifier) @name right: (lambda)) @fn
(assignment left: (identifier) @name) @var
(assignment left: (pattern_list (identifier) @name)) @var
