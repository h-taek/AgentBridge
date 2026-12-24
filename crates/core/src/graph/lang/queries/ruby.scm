(method name: (_) @name) @def.function
(singleton_method name: (_) @name) @def.function @static
(singleton_class (body_statement (method name: (_) @name) @def.function @static))
(class name: (_) @name) @def.class
(module name: (_) @name) @def.class
(superclass [(constant) (scope_resolution)] @extends)
((call method: (identifier) @_m arguments: (argument_list [(constant) (scope_resolution)] @extends)) (#match? @_m "^(include|extend|prepend)$"))
(call !receiver method: (identifier) @call)
(call receiver: (_) @recv method: (identifier) @call)
; 괄호 없이 이름만 쓴 문장은 호출이다.
(body_statement (identifier) @call)
(assignment right: (identifier) @call)
(argument_list (identifier) @call)
(return (argument_list (identifier) @call))
((call receiver: (constant) @call method: (identifier) @_m) (#eq? @_m "new"))
((call receiver: (scope_resolution scope: (_) @recv name: (constant) @call) method: (identifier) @_m) (#eq? @_m "new"))
((call !receiver method: (identifier) @_m arguments: (argument_list . (string))) @import (#match? @_m "^(require|require_relative)$"))

; 값의 흐름
(assignment left: (identifier) @assign right: (_) @value)
(assignment left: (left_assignment_list) @assigns right: (_) @values)
(assignment left: (instance_variable) @field right: (_) @value)
(method_parameters (identifier) @param)
(method_parameters (optional_parameter name: (identifier) @param value: (_) @value) @optional)
(method_parameters (keyword_parameter name: (identifier) @param) @optional)
(block_parameters (identifier) @param)
(return (argument_list . (_) @ret))
(method body: (body_statement (_) @ret .))
(method_parameters (splat_parameter) @optional)
(method_parameters (hash_splat_parameter) @optional)
(method_parameters (block_parameter) @optional)
(splat_parameter name: (identifier) @param)
(hash_splat_parameter name: (identifier) @param)
(block_parameter name: (identifier) @param)
(exception_variable (identifier) @var)
(destructured_parameter (identifier) @param.part)
(for pattern: (identifier) @var)
(operator_assignment left: (identifier) @assign right: (_) @value)
(operator_assignment left: (instance_variable) @field right: (_) @value)
(lambda_parameters (identifier) @param)
(keyword_pattern key: (hash_key_symbol) @var !value)
(assignment left: (call receiver: (_) @recv method: (identifier) @call.set))
(yield (argument_list)? @yield.args) @yield
(block_body (identifier) @call)
