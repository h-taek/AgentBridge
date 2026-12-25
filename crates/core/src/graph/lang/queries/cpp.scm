(alias_declaration name: (type_identifier) @name type: (_) @alias) @def.type
(class_specifier name: (type_identifier) @name body: (_)) @def.class
(class_specifier name: (qualified_identifier) @name body: (_)) @def.class
(struct_specifier name: (qualified_identifier) @name body: (_)) @def.struct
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
(new_expression type: (qualified_identifier scope: (_) @recv name: (type_identifier) @call))
(call_expression function: (qualified_identifier scope: (_) @recv name: (template_function name: (identifier) @call)))
(call_expression function: (qualified_identifier !scope name: (identifier) @call.global))
(call_expression function: (qualified_identifier !scope name: (qualified_identifier scope: (_) @recv name: (identifier) @call)))
(namespace_definition name: (_) @name body: (_)) @space
(namespace_definition !name) @space
(using_declaration "namespace" [(identifier) (qualified_identifier) (nested_namespace_specifier)] @using)

; 구현이 없는 가상 함수
(field_declaration declarator: (function_declarator declarator: (field_identifier) @name) default_value: (number_literal)) @def.function
(field_declaration declarator: (_ (function_declarator declarator: (field_identifier) @name)) default_value: (number_literal)) @def.function
; 값의 흐름
(parameter_declaration type: (_) @type declarator: (reference_declarator (identifier) @param))
(declaration type: (_) @type declarator: (init_declarator declarator: (reference_declarator (identifier) @var) value: (_) @value))
(optional_parameter_declaration type: (_) @type declarator: (identifier) @param) @optional
(variadic_parameter_declaration) @optional
(for_range_loop type: (_) @type declarator: (reference_declarator (identifier) @var) right: (_) @value.each)
(for_range_loop type: (_) @type declarator: (identifier) @var right: (_) @value.each)
(condition_clause value: (declaration type: (_) @type declarator: (identifier) @var value: (_) @value))
(condition_clause value: (declaration type: (_) @type declarator: (pointer_declarator declarator: (identifier) @var) value: (_) @value))
(field_declaration type: (_) @returns declarator: (function_declarator))
(field_declaration type: (_) @returns declarator: (pointer_declarator declarator: (function_declarator)))
(using_declaration . (qualified_identifier) @using.name)
(variadic_parameter_declaration) @variadic
(parameter_declaration type: (_) @type declarator: (abstract_reference_declarator)) @param.unnamed
(for_range_loop declarator: (_ (structured_binding_declarator (identifier) @var.part)) right: (_) @value.each)
(for_range_loop declarator: (structured_binding_declarator (identifier) @var.part) right: (_) @value.each)
(field_declaration type: (_) @type declarator: (reference_declarator (field_identifier) @field))
(field_declaration declarator: (function_declarator declarator: (parenthesized_declarator (pointer_declarator declarator: (field_identifier) @field))))
(function_definition declarator: (function_declarator declarator: [(operator_name) (destructor_name)] @name)) @def.function
(function_definition declarator: (_ (function_declarator declarator: (operator_name) @name))) @def.function
(function_definition declarator: (function_declarator declarator: (qualified_identifier scope: (_) @parent name: (operator_name) @name))) @def.function
(function_definition declarator: (_ (function_declarator declarator: (qualified_identifier scope: (_) @parent name: (operator_name) @name)))) @def.function
; `new` 없이 만드는 것
(declaration type: (type_identifier) @call declarator: [(identifier) (init_declarator declarator: (identifier) value: [(argument_list) (initializer_list)])])
(compound_literal_expression type: (type_identifier) @call)
(declaration type: (template_type name: (type_identifier) @call) declarator: [(identifier) (init_declarator declarator: (identifier) value: [(argument_list) (initializer_list)])])
(compound_literal_expression type: (template_type name: (type_identifier) @call))
(declaration type: (qualified_identifier scope: (_) @recv name: (type_identifier) @call) declarator: [(identifier) (init_declarator declarator: (identifier) value: [(argument_list) (initializer_list)])])
(compound_literal_expression type: (qualified_identifier scope: (_) @recv name: (type_identifier) @call))
(declaration type: (qualified_identifier scope: (_) @recv name: (template_type name: (type_identifier) @call)) declarator: [(identifier) (init_declarator declarator: (identifier) value: [(argument_list) (initializer_list)])])
(compound_literal_expression type: (qualified_identifier scope: (_) @recv name: (template_type name: (type_identifier) @call)))
(declaration type: (qualified_identifier name: (qualified_identifier scope: (_) @recv name: (type_identifier) @call)) declarator: [(identifier) (init_declarator declarator: (identifier) value: [(argument_list) (initializer_list)])])
(compound_literal_expression type: (qualified_identifier name: (qualified_identifier scope: (_) @recv name: (type_identifier) @call)))
; `Kid() : Base(1) {}`
(field_initializer_list (field_initializer (field_identifier) @call))
(field_initializer_list (field_initializer (template_method name: (field_identifier) @call)))
(field_initializer_list (field_initializer (qualified_identifier scope: (_) @recv name: (field_identifier) @call)))
(field_initializer_list (field_initializer (qualified_identifier scope: (_) @recv name: (template_method name: (field_identifier) @call))))
(call_expression function: (qualified_identifier name: (qualified_identifier scope: (_) @recv name: (template_function name: (identifier) @call))))
(call_expression function: (qualified_identifier name: (qualified_identifier name: (qualified_identifier scope: (_) @recv name: [(identifier) @call (template_function name: (identifier) @call)]))))
(call_expression function: (qualified_identifier !scope name: (qualified_identifier name: (qualified_identifier name: (qualified_identifier scope: (_) @recv name: [(identifier) @call (template_function name: (identifier) @call)])))))
(class_specifier name: (template_type name: (type_identifier) @name) body: (_)) @def.class
(struct_specifier name: (template_type name: (type_identifier) @name) body: (_)) @def.struct
(new_expression type: (template_type name: (type_identifier) @call))
(new_expression type: (qualified_identifier scope: (_) @recv name: (template_type name: (type_identifier) @call)))
(new_expression type: (qualified_identifier name: (qualified_identifier scope: (_) @recv name: [(type_identifier) @call (template_type name: (type_identifier) @call)])))
; `A a(f(x));`는 함수 선언으로 읽힌다. 함수 안이면 f를 부른 것이다.
(compound_statement (declaration declarator: (function_declarator parameters: (parameter_list (parameter_declaration type: (type_identifier) @call declarator: (abstract_function_declarator))))))
(compound_statement (declaration declarator: (function_declarator parameters: (parameter_list (parameter_declaration type: (qualified_identifier scope: (_) @recv name: (type_identifier) @call) declarator: (abstract_function_declarator))))))
