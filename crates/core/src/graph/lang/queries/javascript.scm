; JavaScript와 TypeScript가 함께 쓴다.
(function_declaration name: (_) @name) @def.function
(generator_function_declaration name: (_) @name) @def.function
(method_definition name: (_) @name) @def.function
(variable_declarator name: (identifier) @name value: [(arrow_function) (function_expression)]) @def.function
((assignment_expression left: (member_expression object: (_) @_e property: [(property_identifier) (private_property_identifier)] @name) right: [(arrow_function) (function_expression)]) @def.function (#match? @_e "^(module\\.)?exports$"))
(assignment_expression left: (member_expression object: (identifier) @parent property: [(property_identifier) (private_property_identifier)] @name) right: [(arrow_function) (function_expression)]) @def.function
((assignment_expression left: (member_expression object: (member_expression object: (identifier) @parent property: (property_identifier) @_p) property: [(property_identifier) (private_property_identifier)] @name) right: [(arrow_function) (function_expression)]) @def.function (#eq? @_p "prototype"))
(assignment_expression left: (member_expression property: [(property_identifier) (private_property_identifier)] @name) right: [(arrow_function) (function_expression)]) @def.method
(pair key: (property_identifier) @name value: [(arrow_function) (function_expression)]) @def.method
(class_declaration name: (_) @name) @def.class
(variable_declarator name: (identifier) @name value: (class !name)) @def.class
(export_statement value: (class !name)) @def.class
(method_definition "static" @static name: (_) @name) @def.function


(call_expression function: (identifier) @call)
(call_expression function: (member_expression object: (_) @recv property: [(property_identifier) (private_property_identifier)] @call))
(new_expression constructor: (identifier) @call)
(new_expression constructor: (member_expression object: (_) @recv property: [(property_identifier) (private_property_identifier)] @call))

(import_statement) @import
(export_statement source: (_)) @import
(call_expression function: (import) arguments: (arguments . (string) @import))
((call_expression function: (identifier) @_f arguments: (arguments . (string) @import)) (#eq? @_f "require"))
((call_expression function: (member_expression object: (_) @_o property: (property_identifier) @_p) arguments: (arguments . (_) @glob)) (#eq? @_o "import.meta") (#eq? @_p "glob"))

; 값의 흐름
(variable_declarator name: (identifier) @var value: (_)? @value)
(variable_declarator name: (array_pattern (identifier) @var.part) value: (_)? @value)
(variable_declarator name: (object_pattern (shorthand_property_identifier_pattern) @var) value: (_)? @value.unknown)
(variable_declarator name: (object_pattern (pair_pattern value: (identifier) @var)) value: (_)? @value.unknown)
(formal_parameters (_ (object_pattern (shorthand_property_identifier_pattern) @var)))
(assignment_expression left: (identifier) @assign right: (_) @value)
(assignment_expression left: (member_expression object: (this) property: [(property_identifier) (private_property_identifier)] @field) right: (_) @value)
(return_statement (_) @ret)
(arrow_function body: (_) @ret)
(for_in_statement kind: _ left: (identifier) @var)
(for_in_statement kind: _ left: (identifier) @var operator: "of" right: (_) @value.each)
(for_in_statement !kind left: (identifier) @assign operator: "of" right: (_) @value.each)
(for_in_statement kind: _ left: (array_pattern (identifier) @var.part) operator: "of" right: (_) @value.each)
(pair key: (property_identifier) @field value: (_) @value)
(object (shorthand_property_identifier) @field @value)
(export_statement value: (_) @export)
(export_statement "default" declaration: (_) @export)
(export_specifier name: (_) @value alias: (_)? @export.name)
(export_specifier name: (_) @value @export.name !alias)
((assignment_expression left: (member_expression object: (identifier) @_m property: (property_identifier) @_e) right: (_) @export.all) (#eq? @_m "module") (#eq? @_e "exports"))
((assignment_expression left: (member_expression object: (_) @_e property: (property_identifier) @export.name) right: (_) @value) (#match? @_e "^(module\\.)?exports$"))
((assignment_expression left: (member_expression object: (identifier) @field.of property: [(property_identifier) (private_property_identifier)] @field) right: (_) @value) (#not-any-of? @field.of "exports" "module" "window" "globalThis" "self"))
(method_definition "get" @getter name: (_) @name) @def.function
(return_statement (function_expression name: (_) @name) @def.function)
(class name: (_) @name) @def.class
(augmented_assignment_expression left: (identifier) @assign) @value
(yield_expression (_) @gen)
(decorator (identifier) @call)
(call_expression function: (parenthesized_expression (ternary_expression consequence: (identifier) @call)))
(call_expression function: (parenthesized_expression (ternary_expression alternative: (identifier) @call)))
(call_expression function: (call_expression) arguments: (arguments) @call.result)
(call_expression function: (subscript_expression object: (_) @recv index: (string (string_fragment) @call)))
(assignment_expression left: (member_expression object: (_) @store.of property: (property_identifier) @store) right: (_) @store.value)
(export_statement value: [(arrow_function) (function_expression !name)]) @def.function
