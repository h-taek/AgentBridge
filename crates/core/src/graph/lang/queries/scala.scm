((class_definition (modifiers) @ext name: (_) @name) @def.class (#match? @ext "implicit"))
(extension_definition parameters: (_) @ext body: (function_definition name: (_) @name) @def.function)
(function_definition name: (_) @name) @def.function
(function_declaration name: (_) @name) @def.function
(class_definition name: (_) @name) @def.class
(object_definition name: (_) @name) @def.class @static
(trait_definition name: (_) @name) @def.interface
(type_definition name: (_) @name type: (_) @alias) @def.type
(enum_definition name: (_) @name) @def.enum
(extends_clause [(type_identifier) (generic_type) (stable_type_identifier)] @extends)
(call_expression function: (identifier) @call)
(call_expression function: (field_expression value: (_) @recv field: (identifier) @call))
(call_expression function: (generic_function function: (identifier) @call))
(call_expression function: (generic_function function: (field_expression value: (_) @recv field: (identifier) @call)))
(instance_expression (type_identifier) @call)
(instance_expression (generic_type type: (type_identifier) @call))
(import_declaration) @import
(package_clause name: (_) @package)
(package_object name: (_) @package)

; 값의 흐름
(val_definition pattern: (identifier) @var type: (_)? @type value: (_) @value)
(var_definition pattern: (identifier) @var type: (_)? @type value: (_) @value)
(assignment_expression left: (identifier) @assign right: (_) @value)
(class_parameter name: (identifier) @field type: (_) @type)
(parameter name: (identifier) @param type: (_) @type)
(function_definition return_type: (_) @returns)
(function_definition body: (block (_) @ret .))
(function_definition body: [(call_expression) (instance_expression)] @ret)
(function_declaration return_type: (_) @returns)
(parameter name: (identifier) @label)
(parameter default_value: (_)) @optional
(instance_expression . (type_identifier) @extends (template_body))
(instance_expression . (applied_constructor_type . (_) @extends) (template_body))
(instance_expression (compound_type base: (type_identifier) @extends) (template_body))
(instance_expression (compound_type base: (applied_constructor_type . (_) @extends)) (template_body))
(instance_expression (compound_type extra: (type_identifier) @extends) (template_body))
(repeated_parameter_type) @variadic
(lambda_expression parameters: (identifier) @param)
(binding name: (identifier) @param type: (_)? @type)
(case_block (case_clause pattern: (tuple_pattern (identifier) @var.part))) @value.case
(case_block (case_clause pattern: (identifier) @var)) @value.case
(val_declaration name: (identifier) @field type: (_) @type)
(var_declaration name: (identifier) @field type: (_) @type)
(self_type (identifier) (_) @extends)
(infix_expression left: (_) @recv operator: (identifier) @call)
(infix_expression left: (_) @recv operator: (operator_identifier) @call)
(function_definition body: (_) @ret)
(return_expression (_) @ret)
(instance_expression (stable_type_identifier (_) @recv (type_identifier) @call .))
(instance_expression (generic_type type: (stable_type_identifier (_) @recv (type_identifier) @call .)))
(instance_expression (generic_type type: (_) @extends) (template_body))
