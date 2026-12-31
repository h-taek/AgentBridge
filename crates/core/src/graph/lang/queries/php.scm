(function_definition name: (name) @name) @def.function
(method_declaration name: (name) @name) @def.function
(class_declaration name: (name) @name) @def.class
(interface_declaration name: (name) @name) @def.interface
(trait_declaration name: (name) @name) @def.interface
(enum_declaration name: (name) @name) @def.enum
(base_clause (_) @extends)
(class_interface_clause (_) @extends)
(use_declaration (_) @extends)
((method_declaration (static_modifier) @static name: (name) @name) @def.function)
(function_call_expression function: (name) @call)
(function_call_expression function: (qualified_name prefix: (_) @recv (name) @call))
(member_call_expression object: (_) @recv name: (name) @call)
(nullsafe_member_call_expression object: (_) @recv name: (name) @call)
(scoped_call_expression scope: (_) @recv name: (name) @call)
(object_creation_expression (name) @call)
(object_creation_expression (qualified_name prefix: (_) @recv (name) @call))
(namespace_use_declaration) @import
(namespace_definition name: (_) @package !body)
(namespace_definition name: (_) @name body: (_)) @space
(require_expression [(string) (binary_expression (string))] @import)
(require_once_expression [(string) (binary_expression (string))] @import)
(include_expression [(string) (binary_expression (string))] @import)
(include_once_expression [(string) (binary_expression (string))] @import)

; 값의 흐름
(assignment_expression left: (variable_name) @assign right: (_) @value)
((assignment_expression left: (member_access_expression object: (variable_name) @_t name: (name) @field) right: (_) @value) (#eq? @_t "$this"))
(property_declaration type: (_)? @type (property_element name: (variable_name (name) @field)))
(property_promotion_parameter type: (_)? @type name: (variable_name (name) @field))
(property_promotion_parameter type: (_)? @type name: (variable_name) @param)
(simple_parameter type: (_)? @type name: (variable_name) @param)
(function_definition return_type: (_) @returns)
(method_declaration return_type: (_) @returns)
(return_statement (_) @ret)
(simple_parameter default_value: (_)) @optional
(variadic_parameter) @optional
(foreach_statement . (_) @value.item . (variable_name) @var)
(foreach_statement . (_) @value.item . (pair (_) (variable_name) @var))
(catch_clause type: (_) @type name: (variable_name) @var)
(object_creation_expression (qualified_name . "\\" @recv . (name) @call .))
(function_call_expression function: (qualified_name . "\\" @recv . (name) @call .))
(function_call_expression function: (variable_name) @call)
(object_creation_expression (variable_name) @call)
(augmented_assignment_expression left: (variable_name) @assign) @value
(static_variable_declaration name: (variable_name) @var value: (_)? @value)
(yield_expression (array_element_initializer (_) @gen .))
(variadic_parameter type: (_)? @type name: (variable_name) @param)
(arrow_function body: (_) @ret)
(enum_case name: (name) @field.case)
(function_call_expression function: (function_call_expression) arguments: (arguments) @call.result)
(assignment_expression left: (member_access_expression object: (_) @store.of name: (name) @store) right: (_) @store.value)
(function_call_expression function: (parenthesized_expression (member_access_expression)) arguments: (arguments) @call.result)
