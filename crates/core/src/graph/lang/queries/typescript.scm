(method_signature name: (_) @name) @def.function
(abstract_method_signature name: (_) @name) @def.function
(abstract_class_declaration name: (_) @name) @def.class
(internal_module name: (_) @name) @space
(public_field_definition name: (_) @name value: [(arrow_function) (function_expression)]) @def.function
(interface_declaration name: (_) @name) @def.interface
(enum_declaration name: (_) @name) @def.enum
(type_alias_declaration name: (_) @name value: (_) @alias) @def.type
(class_heritage (extends_clause value: (_) @extends))
(class_heritage (implements_clause (_) @extends))
(extends_type_clause (_) @extends)

; 값의 흐름
(variable_declarator name: (identifier) @var type: (_) @type)
(required_parameter pattern: (_) @param type: (_)? @type value: (_)? @value)
(optional_parameter pattern: (_) @param type: (_)? @type)
(required_parameter (accessibility_modifier) pattern: (identifier) @field type: (_) @type)
(arrow_function parameter: (identifier) @param)
(public_field_definition name: (_) @field type: (_)? @type value: (_)? @value)
(property_signature name: (_) @field type: (_) @type)
(function_declaration return_type: (_) @returns)
(method_definition return_type: (_) @returns)
(method_signature return_type: (_) @returns)
(arrow_function return_type: (_) @returns)
(optional_parameter) @optional
(required_parameter value: (_)) @optional
(required_parameter pattern: (rest_pattern)) @optional
(property_signature name: (_) @name type: (type_annotation (function_type))) @def.function
(property_signature type: (type_annotation (function_type return_type: (_) @returns)))
(rest_pattern) @variadic
(required_parameter pattern: (array_pattern (identifier) @param.part))
(optional_parameter (accessibility_modifier) pattern: (identifier) @field type: (_) @type)
(required_parameter "readonly" pattern: (identifier) @field type: (_) @type)
(optional_parameter "readonly" pattern: (identifier) @field type: (_) @type)
(function_expression return_type: (_) @returns)
(function_signature name: (_) @name) @def.function
(function_signature return_type: (_) @returns)
; `await f<T>(x)`는 문법이 `(await f)<T>(x)`로 읽는다.
(call_expression function: (await_expression (identifier) @call) type_arguments: (_))
(call_expression function: (await_expression (member_expression object: (_) @recv property: [(property_identifier) (private_property_identifier)] @call)) type_arguments: (_))
(call_expression function: (non_null_expression (identifier) @call))
(call_expression function: (non_null_expression (member_expression object: (_) @recv property: [(property_identifier) (private_property_identifier)] @call)))
