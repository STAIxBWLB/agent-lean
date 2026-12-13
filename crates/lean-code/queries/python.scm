(class_definition name: (identifier) @name) @cls
(function_definition name: (identifier) @name) @fn
(call function: (identifier) @call)
(call function: (attribute attribute: (identifier) @recv))
(call function: (attribute object: (identifier) @_self attribute: (identifier) @own) (#any-of? @_self "self" "cls"))
; Which assignments count depends on where they stand: see `python_assignment`.
(assignment left: (identifier) @name right: (lambda)) @fn
(assignment left: (identifier) @name) @var
(assignment left: (pattern_list (identifier) @name)) @var
