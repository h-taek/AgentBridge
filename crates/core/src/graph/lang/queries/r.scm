(binary_operator lhs: (identifier) @name operator: ["<-" "=" "<<-"] rhs: (function_definition)) @def.function
(call function: (identifier) @call)
(call function: (namespace_operator lhs: (_) @recv rhs: (identifier) @call))
(call function: (extract_operator lhs: (_) @recv rhs: (identifier) @call))
((call function: (identifier) @_f arguments: (arguments . argument: (argument value: (string) @import))) (#eq? @_f "source"))
