(function_declaration name: (identifier) @name) @def.function
(class_declaration name: (identifier) @name) @def.class
(object_declaration name: (identifier) @name) @def.class
(delegation_specifier (user_type) @extends)
(delegation_specifier (constructor_invocation (user_type) @extends))
(call_expression . (identifier) @call)
(call_expression . (navigation_expression (_) @recv (identifier) @call .))
(import) @import
(package_header) @package
