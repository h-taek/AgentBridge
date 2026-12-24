(binary_operator lhs: (identifier) @name operator: ["<-" "=" "<<-"] rhs: (function_definition)) @def.function
(call function: (identifier) @call)
(call function: (namespace_operator lhs: (_) @recv rhs: (identifier) @call))
(call function: (extract_operator lhs: (_) @recv rhs: (identifier) @call))
((call function: (identifier) @_f arguments: (arguments . argument: (argument value: (string) @import))) (#eq? @_f "source"))

; 값의 흐름
(binary_operator lhs: (identifier) @assign operator: ["<-" "=" "<<-"] rhs: (_) @value)
(parameter name: (identifier) @param)
((call function: (identifier) @_r arguments: (arguments . argument: (argument value: (_) @ret))) (#eq? @_r "return"))
