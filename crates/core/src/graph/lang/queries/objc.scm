; 부모가 없는 @interface는 있는 클래스에 덧붙이는 카테고리다.
(class_interface . (identifier) @name superclass: (_)) @def.class
(class_interface . (identifier) @name category: (_) @ext) @scope
(class_interface . (identifier) @name) @scope
(class_implementation . (identifier) @name category: (_) @ext) @scope
(class_implementation . (identifier) @name) @scope
(protocol_declaration . (identifier) @name) @def.interface
(method_definition . (method_type) . (identifier) @name) @def.function
((method_definition . "+" @static . (method_type) . (identifier) @name) @def.function)
(class_interface superclass: (identifier) @extends)
(message_expression receiver: (_) @recv . method: (identifier) @call)

(protocol_declaration (method_declaration . (method_type) . (identifier) @name) @def.function)
; 값의 흐름
(struct_declaration . (type_identifier) @type (struct_declarator (pointer_declarator declarator: (identifier) @field)))
(method_parameter (method_type (type_name . (_) @type)) (identifier) @param)
(method_definition . (method_type (type_name . (_) @returns)))
(method_definition (method_parameter) (identifier) @label)
(protocol_declaration (method_declaration . (method_type (type_name . (_) @returns))))
(class_interface superclass: (identifier) (parameterized_arguments (type_name (type_identifier) @extends)))
(protocol_declaration (protocol_reference_list (identifier) @extends))
(protocol_declaration (qualified_protocol_interface_declaration (method_declaration . (method_type) . (identifier) @name) @def.function))
(property_declaration (struct_declaration (typedefed_specifier (protocol_reference_list . (identifier) @type)) (struct_declarator (identifier) @field)))
(method_declaration (method_parameter) (identifier) @label)
((protocol_declaration (method_declaration . "+" @static . (method_type) . (identifier) @name) @def.function))

