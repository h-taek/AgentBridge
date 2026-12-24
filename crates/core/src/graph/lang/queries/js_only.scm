(class_heritage (identifier) @extends)

; 값의 흐름
(formal_parameters [(identifier) (object_pattern) (array_pattern) (rest_pattern)] @param)
(formal_parameters (assignment_pattern left: (_) @param right: (_) @value))
(formal_parameters (object_pattern (shorthand_property_identifier_pattern) @var))
(arrow_function parameter: (identifier) @param)
(field_definition property: (_) @field value: (_)? @value)
