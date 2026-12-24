(function_definition name: (name) @name) @def.function
(method_declaration name: (name) @name) @def.function
(class_declaration name: (name) @name) @def.class
(interface_declaration name: (name) @name) @def.interface
(trait_declaration name: (name) @name) @def.interface
(enum_declaration name: (name) @name) @def.enum
(base_clause (_) @extends)
(class_interface_clause (_) @extends)
(function_call_expression function: (name) @call)
(function_call_expression function: (qualified_name (name) @call))
(member_call_expression object: (_) @recv name: (name) @call)
(nullsafe_member_call_expression object: (_) @recv name: (name) @call)
(scoped_call_expression scope: (_) @recv name: (name) @call)
(object_creation_expression (name) @call)
(object_creation_expression (qualified_name (name) @call))
(namespace_use_declaration) @import
(namespace_definition name: (_) @package)
(require_expression [(string) (binary_expression (string))] @import)
(require_once_expression [(string) (binary_expression (string))] @import)
(include_expression [(string) (binary_expression (string))] @import)
(include_once_expression [(string) (binary_expression (string))] @import)
