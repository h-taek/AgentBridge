; 부모가 없는 @interface는 있는 클래스에 덧붙이는 카테고리다.
(class_interface . (identifier) @name superclass: (_)) @def.class
(class_interface . (identifier) @name) @scope
(class_implementation . (identifier) @name) @scope
(protocol_declaration . (identifier) @name) @def.interface
(method_definition . (method_type) . (identifier) @name) @def.function
(class_interface superclass: (identifier) @extends)
(message_expression receiver: (_) @recv . method: (identifier) @call)
