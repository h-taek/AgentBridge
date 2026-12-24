(function_declaration [(user_type) (nullable_type)] @ext . name: (identifier) @name) @def.function
(function_declaration name: (identifier) @name) @def.function
(class_declaration name: (identifier) @name) @def.class
(object_declaration name: (identifier) @name) @def.class
(delegation_specifier (user_type) @extends)
(delegation_specifier (constructor_invocation (user_type) @extends))
(call_expression . (identifier) @call)
(call_expression . (navigation_expression (_) @recv (identifier) @call .))
(import) @import
(package_header) @package

; 값의 흐름
(property_declaration (variable_declaration . (identifier) @var))
(property_declaration (variable_declaration . (identifier) @var . (_) @type))
(property_declaration (variable_declaration . (identifier) @var) . (_) @value)
(class_parameter (identifier) @field . (_) @type)
(function_value_parameters (parameter . (identifier) @param . (_) @type))
(function_declaration (function_value_parameters) . [(user_type) (nullable_type)] @returns)
(function_body . (call_expression) @ret)
(return_expression (_) @ret)
