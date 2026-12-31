(function_declaration [(user_type) (nullable_type)] @ext . name: (identifier) @name) @def.function
(function_declaration name: (identifier) @name) @def.function
(class_declaration "interface" name: (identifier) @name) @def.interface
(class_declaration name: (identifier) @name) @def.class
(object_declaration name: (identifier) @name) @def.class
((class_declaration (modifiers) @split "interface" name: (identifier) @name) @def.interface (#match? @split "expect|actual"))
((class_declaration (modifiers) @split name: (identifier) @name) @def.class (#match? @split "expect|actual"))
((object_declaration (modifiers) @split name: (identifier) @name) @def.class (#match? @split "expect|actual"))
((function_declaration (modifiers) @split name: (identifier) @name) @def.function (#match? @split "expect|actual"))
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
(assignment left: (identifier) @assign right: (_) @value)
(assignment left: (navigation_expression (this_expression) (identifier) @field) right: (_) @value)
(return_expression (_) @ret)
(function_value_parameters (parameter . (identifier) @label))
(function_value_parameters (parameter) @optional . "=")
(for_statement (variable_declaration . (identifier) @var) . (_) @value.each)
(function_body . (navigation_expression) @ret)
(lambda_literal (lambda_parameters (variable_declaration . (identifier) @param)))
(catch_block (identifier) @var . (_) @type)
((parameter_modifier) @variadic (#eq? @variadic "vararg"))
(function_declaration (modifiers (visibility_modifier) @private) name: (identifier) @name (#eq? @private "private")) @def.function
(class_declaration (modifiers (visibility_modifier) @private) name: (identifier) @name (#eq? @private "private")) @def.class
(multi_variable_declaration (variable_declaration . (identifier) @var))
(when_subject (variable_declaration . (identifier) @var) . (_) @value)
(for_statement (multi_variable_declaration (variable_declaration . (identifier) @var.part)) . (_) @value.each)
(property_declaration (multi_variable_declaration (variable_declaration . (identifier) @var.part)) . (_) @value)
(lambda_parameters (multi_variable_declaration (variable_declaration . (identifier) @param.part)))
(lambda_parameters (variable_declaration . (identifier) @param . (_) @type))
(type_alias type: (identifier) @name (_) @alias .) @def.type
(companion_object (identifier) @name) @def.class @static
(companion_object) @def.class @static
(infix_expression . (_) @recv . (identifier) @call)
(function_body . (identifier) @ret)
(function_body . (this_expression) @ret)
(function_body . (if_expression) @ret)
(function_body . (when_expression) @ret)
(function_body . (try_expression) @ret)
(function_body . (binary_expression) @ret)
(function_body . (as_expression) @ret)
(function_body . (index_expression) @ret)
(function_body . (parenthesized_expression) @ret)
((class_declaration (modifiers (class_modifier) @_e) name: (identifier) @name) @def.enum (#eq? @_e "enum"))
(function_value_parameters (parameter . (identifier) @param .))
(enum_class_body (enum_entry (identifier) @field.case))
((type_alias (modifiers) @split type: (identifier) @name (_) @alias .) @def.type (#match? @split "expect|actual"))
(assignment left: (navigation_expression (_) @store.of (identifier) @store .) right: (_) @store.value)
(call_expression (call_expression) (value_arguments) @call.result)
(function_body . (callable_reference) @ret)
