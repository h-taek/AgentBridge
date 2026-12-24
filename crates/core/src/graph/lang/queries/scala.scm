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
