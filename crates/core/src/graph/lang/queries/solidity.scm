(function_definition name: (identifier) @name) @def.function
(constructor_definition "constructor" @name) @def.function
(modifier_definition name: (identifier) @name) @def.function
(event_definition name: (identifier) @name) @def.type
(contract_declaration name: (identifier) @name) @def.class
(library_declaration name: (identifier) @name) @def.class
(interface_declaration name: (identifier) @name) @def.interface
(struct_declaration name: (identifier) @name) @def.struct
(enum_declaration name: (identifier) @name) @def.enum
(inheritance_specifier ancestor: (_) @extends)
(call_expression function: (expression (identifier) @call))
(call_expression function: (expression (member_expression object: (_) @recv property: (identifier) @call)))
(call_expression function: (expression (new_expression name: (type_name (user_defined_type (identifier) @call)))))
(emit_statement name: (expression (identifier) @call))
(import_directive) @import

; 값의 흐름
(state_variable_declaration type: (_) @type name: (identifier) @field)
(variable_declaration_statement (variable_declaration type: (_) @type name: (identifier) @var) value: (_)? @value)
(function_definition (parameter type: (_) @type name: (identifier) @param))
(return_type_definition . (parameter type: (_) @returns))
(return_statement (_) @ret)
(constructor_definition (parameter type: (_) @type name: (identifier) @param))
(using_directive (type_alias (identifier) @lib) source: (_) @lib.type)
(using_directive (type_alias (identifier) @lib) (any_source_type) @lib.type)
(using_directive (using_alias (user_defined_type) @lib) source: (_) @lib.type)
(using_directive (using_alias (user_defined_type) @lib) (any_source_type) @lib.type)
(emit_statement name: (expression (member_expression object: (_) @recv property: (identifier) @call)))
(user_defined_type_definition name: (identifier) @name) @def.struct
(struct_member type: (_) @type name: (identifier) @field)
(modifier_invocation . (identifier) @call)
(error_declaration name: (identifier) @name) @def.type
(revert_statement error: (expression (identifier) @call))
(revert_statement error: (expression (member_expression object: (_) @recv property: (identifier) @call)))
(call_expression function: (expression (struct_expression type: (expression (member_expression object: (_) @recv property: (identifier) @call)))))
(call_expression function: (expression (struct_expression type: (expression (new_expression name: (type_name (user_defined_type (identifier) @call)))))))
(assignment_expression left: (expression (identifier) @assign) right: (_) @value)
