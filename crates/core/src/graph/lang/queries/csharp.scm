(extension_declaration (receiver_parameter type: (_) @ext) (extension_body (method_declaration name: (identifier) @name) @def.function))
(class_declaration (modifier) @split name: (identifier) @name (#eq? @split "partial")) @def.class
(struct_declaration (modifier) @split name: (identifier) @name (#eq? @split "partial")) @def.struct
(interface_declaration (modifier) @split name: (identifier) @name (#eq? @split "partial")) @def.interface
(object_creation_expression type: (qualified_name qualifier: (_) @recv name: (identifier) @call))
((method_declaration name: (identifier) @name parameters: (parameter_list . (parameter (modifier) @ext))) @def.function (#eq? @ext "this"))
(class_declaration name: (identifier) @name) @def.class
(record_declaration name: (identifier) @name) @def.class
(struct_declaration name: (identifier) @name) @def.struct
(interface_declaration name: (identifier) @name) @def.interface
(enum_declaration name: (identifier) @name) @def.enum
(method_declaration name: (identifier) @name) @def.function
(constructor_declaration name: (identifier) @name) @def.function
(local_function_statement name: (identifier) @name) @def.function
(base_list [(identifier) (qualified_name) (generic_name)] @extends)
(invocation_expression function: (identifier) @call)
(invocation_expression function: (generic_name (identifier) @call))
(invocation_expression function: (member_access_expression expression: (_) @recv name: (identifier) @call))
(invocation_expression function: (member_access_expression expression: (_) @recv name: (generic_name (identifier) @call)))
(conditional_access_expression condition: (_) @recv (invocation_expression function: (member_binding_expression name: (identifier) @call)))
(object_creation_expression type: (identifier) @call)
(object_creation_expression type: (generic_name (identifier) @call))
(using_directive) @import
(namespace_declaration name: (_) @name) @space
(file_scoped_namespace_declaration name: (_) @package)

; 값의 흐름
(variable_declaration type: (_) @type (variable_declarator name: (identifier) @var (_)? @value))
(property_declaration type: (_) @type name: (identifier) @field)
(assignment_expression left: (identifier) @assign right: (_) @value)
(assignment_expression left: (member_access_expression expression: "this" name: (identifier) @field) right: (_) @value)
(parameter type: (_)? @type name: (identifier) @param)
(method_declaration returns: (_) @returns)
(return_statement (_) @ret)
(parameter name: (identifier) @label)
(parameter name: (identifier) "=" ) @optional
(foreach_statement type: (_) @type left: (identifier) @var right: (_) @value.each)
(catch_declaration type: (_) @type name: (identifier) @var)
(parameter_list "params" @variadic)
(parameter_list type: (_) @type name: (identifier) @param)
(is_pattern_expression pattern: (declaration_pattern type: (_) @type name: (identifier) @var))
(switch_expression_arm (declaration_pattern type: (_) @type name: (identifier) @var))
(switch_section (declaration_pattern type: (_) @type name: (identifier) @var))
(implicit_parameter) @param
(foreach_statement left: (declaration_expression (parenthesized_variable_designation name: (identifier) @var.part)) right: (_) @value.each)
(record_declaration (parameter_list (parameter type: (_) @type name: (identifier) @field)))
(implicit_object_creation_expression "new" @call.short)
(indexer_declaration type: (_) @returns "this" @name) @def.function
(operator_declaration type: (_) @returns "operator" @name) @def.function
(assignment_expression left: (_) "+=" right: [(identifier) (member_access_expression)] @hand)
(method_declaration body: (arrow_expression_clause (_) @ret))
(local_function_statement type: (_) @returns)
(invocation_expression function: (member_access_expression expression: ["this" "base"] @recv name: (identifier) @call))
(invocation_expression function: (member_access_expression expression: ["this" "base"] @recv name: (generic_name (identifier) @call)))
(receiver_parameter type: (_) @type name: (identifier) @var)
(invocation_expression function: (invocation_expression) arguments: (argument_list) @call.result)
(class_declaration (parameter_list (parameter type: (_) @type name: (identifier) @field)))
(struct_declaration (parameter_list (parameter type: (_) @type name: (identifier) @field)))
(conditional_access_expression condition: (_) @recv (invocation_expression function: (member_binding_expression name: (generic_name (identifier) @call))))
(delegate_declaration name: (identifier) @name) @def.type
(assignment_expression left: (member_access_expression expression: (_) @store.of name: (identifier) @store) right: (_) @store.value)
(object_creation_expression type: (_) @store.of initializer: (initializer_expression (assignment_expression left: (identifier) @store right: (_) @store.value)))
(constructor_initializer ["this" "base"] @call)
(attribute name: (identifier) @call)
(attribute name: (qualified_name qualifier: (_) @recv name: (identifier) @call))
