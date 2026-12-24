(function_declaration name: (identifier) @name) @def.function
(method_declaration receiver: (parameter_list (parameter_declaration type: [(type_identifier) @parent (pointer_type (type_identifier) @parent) (generic_type type: (type_identifier) @parent) (pointer_type (generic_type type: (type_identifier) @parent))])) name: (field_identifier) @name) @def.function
(type_spec name: (type_identifier) @name type: (struct_type)) @def.struct
(type_spec name: (type_identifier) @name type: (interface_type)) @def.interface
(type_spec name: (type_identifier) @name) @def.type
(field_declaration !name type: (_) @extends)
(call_expression function: (identifier) @call)
(call_expression function: (selector_expression operand: (_) @recv field: (field_identifier) @call))
(import_spec) @import

(method_elem name: (field_identifier) @name) @def.function
; 값의 흐름
(short_var_declaration left: (expression_list . (identifier) @var) right: (expression_list . (_) @value))
(var_spec name: (identifier) @var type: (_)? @type value: (expression_list . (_) @value)?)
(assignment_statement left: (expression_list . (identifier) @assign) right: (expression_list . (_) @value))
(method_declaration receiver: (parameter_list (parameter_declaration name: (identifier) @var type: (_) @type)))
(function_declaration parameters: (parameter_list (parameter_declaration name: (identifier) @param type: (_) @type)))
(method_declaration parameters: (parameter_list (parameter_declaration name: (identifier) @param type: (_) @type)))
(func_literal parameters: (parameter_list (parameter_declaration name: (identifier) @param type: (_) @type)))
(field_declaration name: (field_identifier) @field type: (_) @type)
(function_declaration result: (_) @returns)
(method_declaration result: (_) @returns)
(return_statement (expression_list . (_) @ret))
