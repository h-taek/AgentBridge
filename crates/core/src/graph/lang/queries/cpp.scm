(class_specifier name: (type_identifier) @name body: (_)) @def.class
(function_definition declarator: (function_declarator declarator: (field_identifier) @name)) @def.function
(function_definition declarator: (_ (function_declarator declarator: (field_identifier) @name))) @def.function
(function_definition declarator: (function_declarator declarator: (qualified_identifier scope: (_) @parent name: [(identifier) (destructor_name)] @name))) @def.function
(function_definition declarator: (_ (function_declarator declarator: (qualified_identifier scope: (_) @parent name: (identifier) @name)))) @def.function
(function_definition declarator: (function_declarator declarator: (qualified_identifier name: (qualified_identifier scope: (_) @parent name: (identifier) @name)))) @def.function
(function_definition declarator: (reference_declarator (function_declarator declarator: (identifier) @name))) @def.function
(base_class_clause [(type_identifier) (qualified_identifier) (template_type)] @extends)
(call_expression function: (qualified_identifier scope: (_) @recv name: (identifier) @call))
(call_expression function: (qualified_identifier name: (qualified_identifier scope: (_) @recv name: (identifier) @call)))
(call_expression function: (field_expression argument: (_) @recv field: (template_method name: (field_identifier) @call)))
(call_expression function: (template_function name: (identifier) @call))
(new_expression type: (type_identifier) @call)

; 구현이 없는 가상 함수
(field_declaration declarator: (function_declarator declarator: (field_identifier) @name) default_value: (number_literal)) @def.function
(field_declaration declarator: (_ (function_declarator declarator: (field_identifier) @name)) default_value: (number_literal)) @def.function
; 값의 흐름
(parameter_declaration type: (_) @type declarator: (reference_declarator (identifier) @param))
(declaration type: (_) @type declarator: (init_declarator declarator: (reference_declarator (identifier) @var) value: (_) @value))
