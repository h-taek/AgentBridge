(function_declaration name: (identifier) @name) @def.function
(function_declaration name: (dot_index_expression table: (_) @parent field: (identifier) @name)) @def.function
(function_declaration name: (method_index_expression table: (_) @parent method: (identifier) @name)) @def.function
(assignment_statement (variable_list . name: (identifier) @name) (expression_list . value: (function_definition))) @def.function
(assignment_statement (variable_list . name: (dot_index_expression table: (_) @parent field: (identifier) @name)) (expression_list . value: (function_definition))) @def.function
(field name: (identifier) @name value: (function_definition)) @def.function
(function_call name: (identifier) @call)
(function_call name: (dot_index_expression table: (_) @recv field: (identifier) @call))
(function_call name: (method_index_expression table: (_) @recv method: (identifier) @call))
((function_call name: (identifier) @_f arguments: (arguments . (string) @import)) (#eq? @_f "require"))

; 값의 흐름
(assignment_statement (variable_list . name: (identifier) @assign) (expression_list . value: (_) @value))
((assignment_statement (variable_list . name: (dot_index_expression table: (identifier) @_s field: (identifier) @field)) (expression_list . value: (_) @value)) (#eq? @_s "self"))
(parameters name: (identifier) @param)
(return_statement (expression_list . (_) @ret))
