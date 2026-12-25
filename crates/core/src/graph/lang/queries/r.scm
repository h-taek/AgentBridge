(binary_operator lhs: (identifier) @name operator: ["<-" "=" "<<-"] rhs: (function_definition)) @def.function
(call function: (identifier) @call)
(call function: (namespace_operator lhs: (_) @recv rhs: (identifier) @call))
(call function: (extract_operator lhs: (_) @recv rhs: (identifier) @call))
((call function: (identifier) @_f arguments: (arguments . argument: (argument value: (string) @import))) (#eq? @_f "source"))

; 값의 흐름
(binary_operator lhs: (identifier) @assign operator: ["<-" "=" "<<-"] rhs: (_) @value)
(parameter name: (identifier) @param)
((call function: (identifier) @_r arguments: (arguments . argument: (argument value: (_) @ret))) (#eq? @_r "return"))
(argument name: (identifier) @name value: (function_definition)) @def.method
(argument name: (identifier) @field value: (_) @value)
(binary_operator lhs: (parenthesized_expression (function_definition)) operator: ["->" "->>"] rhs: (identifier) @name) @def.function
(parameter name: (identifier) @param default: (_) @value) @optional
((binary_operator lhs: (_) operator: "special" @_p rhs: (identifier) @call) (#eq? @_p "%>%"))
(binary_operator operator: "special" @call)
((call function: (identifier) @_d arguments: (arguments . argument: (argument value: (string content: (string_content) @call)))) (#eq? @_d "do.call"))
(argument name: (identifier) @field value: (_) @value)
(call function: (call) arguments: (arguments) @call.result)
(function_definition body: (braced_expression (_) @ret .))
(function_definition body: [(call) (identifier) (extract_operator) (function_definition)] @ret)
(binary_operator lhs: (string content: (string_content) @name) operator: ["<-" "=" "<<-"] rhs: (function_definition)) @def.function
((call function: (_) @_c arguments: (arguments argument: (argument name: (identifier) @field value: (_) @value))) (#match? @_c "R6Class$") (#eq? @field "inherit"))
