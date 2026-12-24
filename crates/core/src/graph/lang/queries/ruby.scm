(method name: (_) @name) @def.function
(singleton_method name: (_) @name) @def.function
(class name: (_) @name) @def.class
(module name: (_) @name) @def.class
(superclass [(constant) (scope_resolution)] @extends)
((call method: (identifier) @_m arguments: (argument_list [(constant) (scope_resolution)] @extends)) (#match? @_m "^(include|extend|prepend)$"))
(call !receiver method: (identifier) @call)
(call receiver: (_) @recv method: (identifier) @call)
; 괄호 없이 이름만 쓴 문장은 호출이다.
(body_statement (identifier) @call)
((call receiver: (constant) @call method: (identifier) @_m) (#eq? @_m "new"))
((call !receiver method: (identifier) @_m arguments: (argument_list . (string))) @import (#match? @_m "^(require|require_relative)$"))

; 값의 흐름
(assignment left: (identifier) @assign right: (_) @value)
(assignment left: (instance_variable) @field right: (_) @value)
(method_parameters (identifier) @param)
(method_parameters (optional_parameter name: (identifier) @param value: (_) @value))
(method_parameters (keyword_parameter name: (identifier) @param))
(block_parameters (identifier) @param)
(return (argument_list . (_) @ret))
(method body: (body_statement (_) @ret .))
