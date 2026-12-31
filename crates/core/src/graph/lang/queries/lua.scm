(function_declaration name: (identifier) @name) @def.function
(function_declaration name: (dot_index_expression table: (_) @parent field: (identifier) @name)) @def.function
(function_declaration name: (method_index_expression table: (_) @parent method: (identifier) @name)) @def.function
(assignment_statement (variable_list . name: (identifier) @name) (expression_list . value: (function_definition))) @def.function
(assignment_statement (variable_list . name: (dot_index_expression table: (_) @parent field: (identifier) @name)) (expression_list . value: (function_definition))) @def.function
(field name: (identifier) @name value: (function_definition)) @def.function
(function_call name: (identifier) @call)
(function_call name: (dot_index_expression table: (_) @recv field: (identifier) @call))
(function_call name: (method_index_expression table: (_) @recv method: (identifier) @call))
((function_call name: (identifier) @_f arguments: (arguments (string) @import)) (#eq? @_f "require"))

; 값의 흐름
(assignment_statement (variable_list) @assigns (expression_list) @values)
((assignment_statement (variable_list . name: (dot_index_expression table: (identifier) @_s field: (identifier) @field)) (expression_list . value: (_) @value)) (#eq? @_s "self"))
(parameters name: (identifier) @param)
(return_statement (expression_list . (_) @ret .))
(return_statement (expression_list (_) . (_)) @ret)
(field name: (identifier) @field value: (_) @value)
(for_generic_clause (variable_list (identifier) . (identifier) @var) (expression_list . (function_call arguments: (arguments . (_) @value.each))))
(chunk (return_statement (expression_list . (_) @export.all)))
(variable_declaration (variable_list name: (identifier) @var))
((assignment_statement (variable_list . name: (dot_index_expression table: (identifier) @field.of field: (identifier) @field)) (expression_list . value: (_) @value)) (#not-eq? @field.of "self"))
((assignment_statement (variable_list . name: (dot_index_expression table: (identifier) @field.of field: (identifier) @field)) (expression_list . value: (dot_index_expression) @value)) (#not-eq? @field.of "self"))
(function_call name: (bracket_index_expression table: (_) @recv field: (string content: (string_content) @call)))
((function_call name: (identifier) @field arguments: (arguments . (identifier) @field.of . (_) @value)) (#eq? @field "setmetatable"))
(function_call name: (function_call) arguments: (arguments) @call.result)
(chunk (return_statement (expression_list . (function_definition) @def.function .)))
