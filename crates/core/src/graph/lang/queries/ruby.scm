(method name: (_) @name) @def.function
(singleton_method object: (self) name: (_) @name) @def.function @static
(singleton_method object: (constant) @parent name: (_) @name) @def.function @static
(singleton_class (body_statement (method name: (_) @name) @def.function @static))
(class name: (_) @name) @def.class
(module name: (_) @name) @def.class
(superclass [(constant) (scope_resolution)] @extends)
((call method: (identifier) @_m arguments: (argument_list [(constant) (scope_resolution)] @extends)) (#match? @_m "^(include|extend|prepend)$"))
(call !receiver method: (identifier) @call)
(call receiver: (_) @recv method: (identifier) @call)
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
(block_parameters (optional_parameter name: (identifier) @param value: (_) @value) @optional)
(block_parameters (keyword_parameter name: (identifier) @param) @optional)
(lambda_parameters (optional_parameter name: (identifier) @param value: (_) @value) @optional)
(lambda_parameters (keyword_parameter name: (identifier) @param) @optional)
(return (argument_list . (_) @ret))
(method body: (body_statement (_) @ret .))
(singleton_method body: (body_statement (_) @ret .))
(method_parameters (splat_parameter) @optional)
(method_parameters (hash_splat_parameter) @optional)
(method_parameters (block_parameter) @optional)
(splat_parameter name: (identifier) @param)
(hash_splat_parameter name: (identifier) @param)
(block_parameter name: (identifier) @param)
(exception_variable (identifier) @var)
(destructured_parameter (identifier) @param.part)
(operator_assignment left: (identifier) @assign) @value
(operator_assignment left: (instance_variable) @field right: (_) @value)
(lambda_parameters (identifier) @param)
(keyword_pattern key: (hash_key_symbol) @var !value)
(assignment left: (call receiver: (_) @recv method: (identifier) @call.set))
(yield (argument_list)? @yield.args) @yield

((call receiver: (scope_resolution !scope name: (constant) @call.global) method: (identifier) @_m) (#eq? @_m "new"))
((assignment left: (constant) @name right: (call receiver: (constant) @_s method: (identifier) @_n block: (_)) @_c) @def.class (#any-of? @_s "Struct" "Class" "Module" "Data") (#any-of? @_n "new" "define"))
((call !receiver method: (identifier) @_m arguments: (argument_list . (simple_symbol) @alias.new . (simple_symbol) @alias.old)) (#eq? @_m "alias_method"))
(alias name: (_) @alias.new alias: (_) @alias.old)
(block_parameter) @block
(call receiver: (_) @recv !method arguments: (argument_list) @call)
((call !receiver method: (identifier) @_a arguments: (argument_list (simple_symbol) @field)) (#any-of? @_a "attr_reader" "attr_accessor" "attr_writer"))
((call receiver: (identifier) method: (identifier) @_m arguments: (argument_list . (simple_symbol) @_s [(constant) (scope_resolution)] @extends)) (#match? @_m "^(public_)?send$") (#match? @_s "^:(include|extend|prepend)$"))
(assignment left: (constant) @name right: [(constant) (scope_resolution)] @alias) @def.type
