(function_declaration signature: (function_signature name: (identifier) @name)) @def.function
(method_declaration signature: (method_signature (function_signature name: (identifier) @name))) @def.function
(method_declaration signature: (method_signature (getter_signature name: (identifier) @name))) @def.function
(class_declaration name: (identifier) @name) @def.class
(mixin_declaration (identifier) @name) @def.class
(extension_declaration name: (identifier) @name body: (_) @ext) @def.class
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

(declaration (function_signature name: (identifier) @name)) @def.function
; 값의 흐름
(initialized_variable_declaration (type)? @type name: (identifier) @var value: (_)? @value)
(declaration (type) @type (initialized_identifier_list (initialized_identifier name: (identifier) @field)))
(initialized_identifier name: (identifier) @field value: (_) @value)
(formal_parameter (type)? @type name: (identifier) @param)
(function_signature return_type: (_) @returns)
(return_statement (_) @ret)
