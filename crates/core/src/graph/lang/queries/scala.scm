((class_definition (modifiers) @ext name: (_) @name) @def.class (#match? @ext "implicit"))
(extension_definition parameters: (_) @ext body: (function_definition name: (_) @name) @def.function)
(function_definition name: (_) @name) @def.function
(function_declaration name: (_) @name) @def.function
(class_definition name: (_) @name) @def.class
(object_definition name: (_) @name) @def.class
(trait_definition name: (_) @name) @def.interface
(enum_definition name: (_) @name) @def.enum
(extends_clause [(type_identifier) (generic_type) (stable_type_identifier)] @extends)
(call_expression function: (identifier) @call)
(call_expression function: (field_expression value: (_) @recv field: (identifier) @call))
(call_expression function: (generic_function function: (identifier) @call))
(instance_expression (type_identifier) @call)
(instance_expression (generic_type type: (type_identifier) @call))
(import_declaration) @import
(package_clause name: (_) @package)

; 값의 흐름
(val_definition pattern: (identifier) @var type: (_)? @type value: (_) @value)
(var_definition pattern: (identifier) @var type: (_)? @type value: (_) @value)
(class_parameter name: (identifier) @field type: (_) @type)
(parameter name: (identifier) @param type: (_) @type)
(function_definition return_type: (_) @returns)
(function_definition body: (block (_) @ret .))
(function_definition body: [(call_expression) (instance_expression)] @ret)
