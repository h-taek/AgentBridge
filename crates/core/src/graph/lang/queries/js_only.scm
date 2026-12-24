(class_heritage [(identifier) (member_expression)] @extends)
(field_definition property: (_) @name value: [(arrow_function) (function_expression)]) @def.function

; 값의 흐름
(formal_parameters [(identifier) (object_pattern) (array_pattern) (rest_pattern)] @param)
(formal_parameters (assignment_pattern left: (_) @param right: (_) @value))
(formal_parameters (object_pattern (shorthand_property_identifier_pattern) @var))
(arrow_function parameter: (identifier) @param)
(field_definition property: (_) @field value: (_)? @value)
(assignment_pattern) @optional
(rest_pattern) @optional
(formal_parameters (array_pattern (identifier) @param.part))
