(function_definition name: (identifier) @name) @def.function
(class_definition name: (identifier) @name) @def.class
(class_definition superclasses: (argument_list [(identifier) (attribute)] @extends))
(call function: (identifier) @call)
(call function: (attribute object: (_) @recv attribute: (identifier) @call))
(import_statement) @import
(import_from_statement) @import
