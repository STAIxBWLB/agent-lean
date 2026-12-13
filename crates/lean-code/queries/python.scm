(class_definition name: (identifier) @name) @cls
(function_definition name: (identifier) @name) @fn
(call function: (identifier) @call)
(call function: (attribute object: (_) @object attribute: (identifier) @recv))
; Which assignments count depends on where they stand: see `python_assignment`.
(assignment left: (identifier) @name right: (lambda)) @fn
(assignment left: (identifier) @name) @var
(assignment left: (pattern_list (identifier) @name)) @var
