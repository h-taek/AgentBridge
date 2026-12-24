(function_definition name: (identifier) @name) @def.function
(class_definition name: (identifier) @name) @def.class
(class_definition superclasses: (argument_list [(identifier) (attribute)] @extends))
(call function: (identifier) @call)
(call function: (attribute object: (_) @recv attribute: (identifier) @call))
(import_statement) @import
(import_from_statement) @import

; 값의 흐름
(assignment left: (identifier) @assign type: (_)? @type right: (_)? @value)
((assignment left: (attribute object: (identifier) @_s attribute: (identifier) @field) type: (_)? @type right: (_)? @value) (#eq? @_s "self"))
(as_pattern (_) @value alias: (as_pattern_target (identifier) @assign))
(for_statement left: (identifier) @var)
(parameters (identifier) @param)
(parameters (typed_parameter . (identifier) @param type: (_) @type))
(parameters (default_parameter name: (identifier) @param value: (_) @value))
(parameters (typed_default_parameter name: (identifier) @param type: (_) @type))
(lambda_parameters (identifier) @param)
(function_definition return_type: (_) @returns)
(return_statement (_) @ret)
(assignment left: (pattern_list (identifier) @var))
(for_statement left: (pattern_list (identifier) @var))
