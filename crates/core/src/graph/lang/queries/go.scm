(function_declaration name: (identifier) @name) @def.function
(method_declaration receiver: (parameter_list (parameter_declaration type: [(type_identifier) @parent (pointer_type (type_identifier) @parent) (generic_type type: (type_identifier) @parent) (pointer_type (generic_type type: (type_identifier) @parent))])) name: (field_identifier) @name) @def.function
(type_spec name: (type_identifier) @name type: (struct_type)) @def.struct
(type_spec name: (type_identifier) @name type: (interface_type)) @def.interface
(type_spec name: (type_identifier) @name) @def.type
(field_declaration !name type: (_) @extends)
(short_var_declaration left: (expression_list . (identifier) @name .) right: (expression_list . (func_literal) .)) @def.function
(func_literal result: (_) @returns)
(call_expression function: (identifier) @call)
(call_expression function: (selector_expression operand: (_) @recv field: (field_identifier) @call))
(type_conversion_expression type: (generic_type type: (type_identifier) @call))
(type_conversion_expression type: (generic_type type: (qualified_type package: (_) @recv name: (type_identifier) @call)))
(call_expression function: (type_instantiation_expression type: (type_identifier) @call))
(import_spec) @import
(package_clause (package_identifier) @package)

(method_elem name: (field_identifier) @name) @def.function
; 값의 흐름
(short_var_declaration left: (expression_list) @vars right: (expression_list) @values)
(range_clause left: (expression_list . (_) . (identifier) @var) right: (_) @value.item)
(function_declaration parameters: (parameter_list (variadic_parameter_declaration) @optional))
(method_declaration parameters: (parameter_list (variadic_parameter_declaration) @optional))
(method_elem result: (_) @returns)
(var_spec name: (identifier) @var type: (_)? @type value: (expression_list . (_) @value)?)
(assignment_statement left: (expression_list) @assigns right: (expression_list) @values)
(method_declaration receiver: (parameter_list (parameter_declaration name: (identifier) @var type: (_) @type)))
(function_declaration parameters: (parameter_list (parameter_declaration name: (identifier) @param type: (_) @type)))
(method_declaration parameters: (parameter_list (parameter_declaration name: (identifier) @param type: (_) @type)))
(func_literal parameters: (parameter_list (parameter_declaration name: (identifier) @param type: (_) @type)))
(field_declaration name: (field_identifier) @field type: (_) @type)
(function_declaration result: (_) @returns)
(method_declaration result: (_) @returns)
(return_statement (expression_list . (_) @ret))
(type_switch_statement alias: (expression_list . (identifier) @var) value: (_) @value)
(function_declaration parameters: (parameter_list (variadic_parameter_declaration name: (identifier) @param)))
(method_declaration parameters: (parameter_list (variadic_parameter_declaration name: (identifier) @param)))
(func_literal parameters: (parameter_list (variadic_parameter_declaration name: (identifier) @param)))
(type_alias name: (type_identifier) @name type: (_) @alias) @def.type
(interface_type (type_elem . (_) @extends .))
(var_spec name: (identifier) . name: (identifier) value: (expression_list) @values) @vars
(var_spec name: (identifier) @var type: (_) @type)
(function_declaration parameters: (parameter_list (variadic_parameter_declaration name: (identifier) @param type: (_) @type)))
(method_declaration parameters: (parameter_list (variadic_parameter_declaration name: (identifier) @param type: (_) @type)))
(func_literal parameters: (parameter_list (variadic_parameter_declaration name: (identifier) @param type: (_) @type)))
(field_declaration !name type: (_) @field @type)
(call_expression function: (call_expression) arguments: (argument_list) @call.result)
(assignment_statement left: (expression_list . (selector_expression operand: (_) @store.of field: (field_identifier) @store) .) right: (expression_list . (_) @store.value .))
(composite_literal type: [(type_identifier) (qualified_type)] @store.of body: (literal_value (keyed_element key: (literal_element (identifier) @store) value: (literal_element (_) @store.value))))
; 값을 만드는 것
(composite_literal type: (type_identifier) @call)
(composite_literal type: (qualified_type package: (_) @recv name: (type_identifier) @call))
(composite_literal type: (generic_type type: (type_identifier) @call))
