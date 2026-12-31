(class_declaration name: (identifier) @name) @def.class
(record_declaration name: (identifier) @name) @def.class
(interface_declaration name: (identifier) @name) @def.interface
(annotation_type_declaration name: (identifier) @name) @def.interface
(enum_declaration name: (identifier) @name) @def.enum
(method_declaration name: (identifier) @name) @def.function
(constructor_declaration name: (identifier) @name) @def.function
(superclass (_) @extends)
(super_interfaces (type_list (_) @extends))
(extends_interfaces (type_list (_) @extends))
(method_invocation !object name: (identifier) @call)
(method_invocation object: (_) @recv name: (identifier) @call)
(object_creation_expression type: (type_identifier) @call)
(object_creation_expression type: (generic_type (type_identifier) @call))
(object_creation_expression type: (scoped_type_identifier (_) @recv (type_identifier) @call .))
(import_declaration) @import
(package_declaration) @package

; 값의 흐름
(local_variable_declaration type: (_) @type declarator: (variable_declarator name: (identifier) @var value: (_)? @value))
(field_declaration type: (_) @type declarator: (variable_declarator name: (identifier) @field value: (_)? @value))
(enhanced_for_statement type: (_) @type name: (identifier) @var value: (_) @value.each)
(resource type: (_) @type name: (identifier) @var value: (_) @value)
(formal_parameters (spread_parameter) @optional)
(catch_formal_parameter (catch_type) @type name: (identifier) @var)
(assignment_expression left: (identifier) @assign right: (_) @value)
(assignment_expression left: (field_access object: (this) field: (identifier) @field) right: (_) @value)
(formal_parameter type: (_) @type name: (identifier) @param)
(method_declaration type: (_) @returns)
(return_statement (_) @ret)
((method_declaration (modifiers) @static name: (identifier) @name) @def.function (#match? @static "static"))
(lambda_expression parameters: (identifier) @param)
(inferred_parameters (identifier) @param)
(object_creation_expression type: (_) @extends (class_body))
(spread_parameter) @variadic
(spread_parameter (_) @type (variable_declarator name: (identifier) @param))
(instanceof_expression right: (_) @type name: (identifier) @var)
(type_pattern (_) @type (identifier) @var)
(record_declaration parameters: (formal_parameters (formal_parameter type: (_) @type name: (identifier) @field)))
(object_creation_expression type: (generic_type (scoped_type_identifier (_) @recv (type_identifier) @call .)))
(enum_constant name: (identifier) @field.case)
(method_reference) @hand
(explicit_constructor_invocation constructor: [(this) (super)] @call)
