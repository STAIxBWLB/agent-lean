(function_definition name: (word) @name) @fn
((program (variable_assignment name: (variable_name) @name) @var)
 (#match? @name "^[A-Z][A-Z0-9_]+$"))
((program (declaration_command (variable_assignment name: (variable_name) @name) @var))
 (#match? @name "^[A-Z][A-Z0-9_]+$"))
((command name: (command_name (word) @call))
 (#not-match? @call "[/\\\\]"))
