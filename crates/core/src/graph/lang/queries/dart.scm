(function_declaration signature: (function_signature name: (identifier) @name)) @def.function
(method_declaration signature: (method_signature (function_signature name: (identifier) @name))) @def.function
(method_declaration signature: (method_signature (getter_signature name: (identifier) @name))) @def.function
(class_declaration name: (identifier) @name) @def.class
(mixin_declaration (identifier) @name) @def.class
(extension_declaration name: (identifier) @name) @def.class
(enum_declaration name: (identifier) @name) @def.enum
(superclass type: (_) @extends)
(mixins (_) @extends)
(interfaces (_) @extends)
(call_expression function: (identifier) @call)
(call_expression function: (member_expression object: (_) @recv property: (identifier) @call))
(call_expression function: (member_expression property: (identifier) @call.self))
(import_specification) @import
(library_export) @import
(part_directive) @import
