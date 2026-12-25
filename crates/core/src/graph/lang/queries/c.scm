; C · C++ · Objective-C가 함께 쓴다. 몸통이 있는 것만 정의다(선언만 있는 줄은 세지 않는다).
(function_definition declarator: (function_declarator declarator: (identifier) @name)) @def.function
(function_definition declarator: (pointer_declarator declarator: (function_declarator declarator: (identifier) @name))) @def.function
(function_definition declarator: (pointer_declarator declarator: (pointer_declarator declarator: (function_declarator declarator: (identifier) @name)))) @def.function
(struct_specifier name: (type_identifier) @name body: (_)) @def.struct
(union_specifier name: (type_identifier) @name body: (_)) @def.struct
(enum_specifier name: (type_identifier) @name body: (_)) @def.enum
(type_definition type: (_) @alias declarator: (type_identifier) @name) @def.type
(type_definition type: (_) @alias declarator: (pointer_declarator declarator: (type_identifier) @name)) @def.type
(preproc_function_def name: (identifier) @name) @def.macro
(call_expression function: (identifier) @call)
(call_expression function: (field_expression argument: (_) @recv field: (field_identifier) @call))
(preproc_include path: [(string_literal) (system_lib_string)] @import)

; 값의 흐름
(declaration type: (_) @type declarator: (identifier) @var)
(declaration type: (_) @type declarator: (pointer_declarator declarator: (identifier) @var))
(declaration type: (_) @type declarator: (init_declarator declarator: (identifier) @var value: (_) @value))
(declaration type: (_) @type declarator: (init_declarator declarator: (pointer_declarator declarator: (identifier) @var) value: (_) @value))
(assignment_expression left: (identifier) @assign right: (_) @value)
(parameter_declaration type: (_) @type declarator: (identifier) @param)
(parameter_declaration type: (_) @type declarator: (pointer_declarator declarator: (identifier) @param))
(field_declaration type: (_) @type declarator: (field_identifier) @field)
(field_declaration type: (_) @type declarator: (pointer_declarator declarator: (field_identifier) @field))
(function_definition type: (_) @returns)
(return_statement (_) @ret)
(function_definition (storage_class_specifier) @private declarator: (function_declarator declarator: (identifier) @name) (#eq? @private "static")) @def.function
(function_definition (storage_class_specifier) @private declarator: (_ (function_declarator declarator: (identifier) @name)) (#eq? @private "static")) @def.function
(call_expression function: (parenthesized_expression (identifier) @call))
(parameter_declaration declarator: (function_declarator declarator: (parenthesized_declarator (pointer_declarator declarator: (identifier) @param))))
(declaration declarator: (init_declarator declarator: (function_declarator declarator: (parenthesized_declarator (pointer_declarator declarator: (identifier) @var))) value: (_) @value))
(declaration declarator: (function_declarator declarator: (parenthesized_declarator (pointer_declarator declarator: (identifier) @var))))
((parameter_declaration type: (_) @type !declarator) @param.unnamed (#not-eq? @type "void"))
(parameter_declaration type: (_) @type declarator: [(abstract_pointer_declarator) (abstract_function_declarator) (abstract_array_declarator)]) @param.unnamed
(declaration declarator: (function_declarator declarator: (identifier) @declares))
(declaration declarator: (pointer_declarator declarator: (function_declarator declarator: (identifier) @declares)))
(declaration declarator: (pointer_declarator declarator: (pointer_declarator declarator: (function_declarator declarator: (identifier) @declares))))
(call_expression function: (parenthesized_expression (pointer_expression argument: (identifier) @call)))
(call_expression function: (parenthesized_expression (pointer_expression argument: (field_expression argument: (_) @recv field: (field_identifier) @call))))
(call_expression function: (subscript_expression argument: (identifier) @call))
(declaration type: (_) @type declarator: (init_declarator declarator: (array_declarator declarator: (identifier) @var) value: (_) @value))
(assignment_expression left: (field_expression argument: (_) @store.of field: (field_identifier) @store) right: [(identifier) (pointer_expression argument: (identifier))] @store.value)
(declaration type: (_) @store.of declarator: (init_declarator declarator: (identifier) value: (initializer_list (initializer_pair designator: (field_designator (field_identifier) @store) value: [(identifier) (pointer_expression argument: (identifier))] @store.value))))
(declaration type: (_) @type declarator: (array_declarator declarator: (identifier) @var))
(declaration type: (_) @type declarator: (init_declarator declarator: (pointer_declarator declarator: (array_declarator declarator: (identifier) @var)) value: (_) @value))
(declaration type: (_) @type declarator: (pointer_declarator declarator: (array_declarator declarator: (identifier) @var)))
(call_expression function: (parenthesized_expression (conditional_expression consequence: (identifier) @call)))
(call_expression function: (parenthesized_expression (conditional_expression alternative: (identifier) @call)))
(call_expression function: (call_expression) arguments: (argument_list) @call.result)
