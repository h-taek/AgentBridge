(class_declaration declaration_kind: "class" name: (type_identifier) @name) @def.class
(class_declaration declaration_kind: "actor" name: (type_identifier) @name) @def.class
(class_declaration declaration_kind: "struct" name: (type_identifier) @name) @def.struct
(class_declaration declaration_kind: "enum" name: (type_identifier) @name) @def.enum
(class_declaration declaration_kind: "extension" @ext name: (_) @name) @scope
(protocol_declaration name: (type_identifier) @name) @def.interface
(function_declaration name: (simple_identifier) @name) @def.function
(protocol_function_declaration name: (simple_identifier) @name) @def.function
(init_declaration "init" @name) @def.function
(inheritance_specifier inherits_from: (_) @extends)
(call_expression . (simple_identifier) @call)
(call_expression . (navigation_expression target: (_) @recv suffix: (navigation_suffix suffix: (simple_identifier) @call)))
(import_declaration) @import

; 값의 흐름
(property_declaration name: (pattern bound_identifier: (simple_identifier) @var) (type_annotation)? @type value: (_)? @value)
(parameter name: (simple_identifier) @param . (_) @type)
(parameter external_name: (simple_identifier) @label name: (simple_identifier))
(parameter !external_name name: (simple_identifier) @label)
(function_declaration (parameter) @optional . default_value: (_))
(protocol_function_declaration name: [(user_type) (optional_type) (array_type) (dictionary_type) (tuple_type) (opaque_type) (existential_type) (function_type) (protocol_composition_type)] @returns)
(if_statement bound_identifier: (simple_identifier) @var . condition: (_) @value.inner)
(guard_statement bound_identifier: (simple_identifier) @var . condition: (_) @value.inner)
(for_statement item: (pattern bound_identifier: (simple_identifier) @var) collection: (_) @value.each)
(function_declaration name: [(user_type) (optional_type) (array_type)] @returns)
(assignment target: (directly_assignable_expression (simple_identifier) @assign) result: (_) @value)
(assignment target: (directly_assignable_expression (navigation_expression target: (self_expression) suffix: (navigation_suffix suffix: (simple_identifier) @field))) result: (_) @value)
(control_transfer_statement result: (_) @ret)
(catch_block error: (pattern (pattern bound_identifier: (simple_identifier) @var) name: (_) @type))
(function_declaration "..." @variadic)
(typealias_declaration name: (type_identifier) @name name: (_) @alias) @def.type
(constructor_expression constructed_type: (user_type . (type_identifier) @call .))
(constructor_expression constructed_type: (user_type . (type_identifier) @call . (type_arguments)))
(function_declaration (modifiers (visibility_modifier) @private) name: (simple_identifier) @name (#any-of? @private "private" "fileprivate")) @def.function
(class_declaration (modifiers (visibility_modifier) @private) name: (type_identifier) @name (#any-of? @private "private" "fileprivate")) @def.class
(lambda_parameter name: (simple_identifier) @param)
(lambda_parameter . name: (simple_identifier) @param . name: (_) @type)
(parameter name: (simple_identifier) @param (parameter_modifiers) . (_) @type)
(call_expression . (prefix_expression target: (simple_identifier) @call.short))
(subscript_declaration "subscript" @name) @def.function
(subscript_declaration name: (_) @returns)
(property_declaration name: (pattern bound_identifier: (simple_identifier) @var) !value computed_value: (computed_property (statements . (_) @value .)))
(function_declaration ["+" "-" "*" "/" "%" "<" ">" "<=" ">=" "==" "!=" "===" "!==" "+=" "-=" "*=" "/=" "%=" "|" "&" "^" "~" "<<" ">>" "++" "--"] @name) @def.function
(function_declaration name: (custom_operator) @name) @def.function
((function_declaration (modifiers) @static name: (simple_identifier) @name) @def.function (#match? @static "(^|\\s)(static|class)(\\s|$)"))
((protocol_function_declaration (modifiers) @static name: (simple_identifier) @name) @def.function (#match? @static "(^|\\s)static(\\s|$)"))
(assignment target: (directly_assignable_expression (navigation_expression target: (_) @store.of suffix: (navigation_suffix suffix: (simple_identifier) @store))) result: (_) @store.value)
(call_expression (call_expression) (call_suffix (value_arguments) @call.result))
