(function_declaration signature: (function_signature name: (identifier) @name)) @def.function
(method_declaration signature: (method_signature (function_signature name: (identifier) @name))) @def.function
(method_declaration signature: (method_signature (getter_signature name: (identifier) @name))) @def.function
(class_declaration name: (identifier) @name) @def.class
(mixin_declaration (identifier) @name) @def.class
(extension_type_declaration name: (extension_type_name . (identifier) @name)) @def.class
(local_function_declaration (function_signature name: (identifier) @name)) @def.function
(extension_declaration name: (identifier) @name class: (_) @ext) @def.class
(enum_declaration name: (identifier) @name) @def.enum
(superclass type: (_) @extends)
(mixins (_) @extends)
(interfaces (_) @extends)
(call_expression function: (identifier) @call)
(call_expression function: (member_expression object: (_) @recv property: (identifier) @call))
(call_expression function: (member_expression property: (identifier) @call.self))
(import_specification) @import
(library_export) @import
(part_directive) @import
(part_of_directive) @import
(call_expression function: (null_aware_member_expression object: (_) @recv property: (identifier) @call))

(declaration (function_signature name: (identifier) @name)) @def.function
; 값의 흐름
(initialized_variable_declaration (type)? @type name: (identifier) @var value: (_)? @value)
(declaration (type) @type (initialized_identifier_list (initialized_identifier name: (identifier) @field)))
(initialized_identifier name: (identifier) @field value: (_) @value)
(formal_parameter (type)? @type name: (identifier) @param)
(function_signature return_type: (_) @returns)
(return_statement (_) @ret)
(optional_formal_parameters (formal_parameter) @optional)
(for_statement (type)? @type name: (identifier) @var value: (_) @value.each)
(extension_type_representation type: (_) @type name: (identifier) @field)
(try_statement (type) @type . (catch_clause exception: (identifier) @var))
(cascade . (_) @recv (cascade_section (cascade_call_expression property: (identifier) @call)))
(function_body "=>" (_) @ret)
(declaration [(constructor_signature (identifier) @alias "." (identifier) @name) (constant_constructor_signature (identifier) @alias "." (identifier) @name)]) @def.function
(method_declaration signature: (method_signature [(constructor_signature (identifier) @alias "." (identifier) @name) (factory_constructor_signature (identifier) @alias "." (identifier) @name)])) @def.function
(call_expression function: (instantiation_expression function: (identifier) @call))
(call_expression function: (instantiation_expression function: (member_expression object: (_) @recv property: (identifier) @call)))
(assignment_expression left: (assignable_expression . (identifier) @assign .) right: (_) @value)
(const_object_expression type: (type . (type_identifier) @call .))
(const_object_expression type: (type . (type_identifier) @recv . (type_identifier) @call .))
(new_expression type: (type . (type_identifier) @call .))
(new_expression type: (type . (type_identifier) @recv . (type_identifier) @call .))
(extension_declaration !name class: (_) @name @ext) @scope
(formal_parameter_list (formal_parameter . (identifier) @param .))
(formal_parameter_list (optional_formal_parameters (formal_parameter . (identifier) @param .)))
(call_expression function: (member_expression . "super" @recv property: (identifier) @call))
(getter_signature return_type: (_) @returns)
(method_declaration signature: (method_signature (operator_signature "operator" @name))) @def.function
(operator_signature return_type: (_) @returns)
(type_alias . (type_identifier) @name (type) @alias) @def.type
(mixin_declaration (type) @extends)
(call_expression function: (static_member_shorthand (identifier) @call.short))
(constructor_invocation type: (type_identifier) @recv constructor: (identifier) @call)
(constructor_invocation type: (type_identifier) @call !constructor)
(initializers (initializer_list_entry "super" . "." . (identifier) @call.super))
(for_element name: (identifier) @var value: (_) @value.each)
(static_final_declaration name: (identifier) @var value: (_) @value)
(top_level_variable_declaration type: (_) @type (_ (static_final_declaration name: (identifier) @var)))
(top_level_variable_declaration type: (_) @type (_ (initialized_identifier name: (identifier) @var value: (_)? @value)))
(enum_entry name: (identifier) @field.case)
(call_expression function: (call_expression) arguments: (arguments) @call.result)
(const_object_expression type: (type . (type_identifier) @call . (type_arguments) .))
(const_object_expression type: (type . (type_identifier) @recv . (type_identifier) @call . (type_arguments) .))
(new_expression type: (type . (type_identifier) @call . (type_arguments) .))
(new_expression type: (type . (type_identifier) @recv . (type_identifier) @call . (type_arguments) .))
(assignment_expression left: (assignable_expression object: (_) @store.of property: (identifier) @store) right: (_) @store.value)
(getter_declaration signature: (getter_signature "get" @getter name: (identifier) @name)) @def.function
(setter_declaration signature: (setter_signature name: (identifier) @name)) @def.function
(method_declaration signature: (method_signature (setter_signature name: (identifier) @name))) @def.function
(call_expression function: (null_assertion_expression value: (identifier) @call))
(call_expression function: (null_assertion_expression value: (member_expression object: (_) @recv property: (identifier) @call)))
(call_expression function: (null_assertion_expression value: (member_expression property: (identifier) @call.self)))
(declaration (redirecting_factory_constructor_signature (identifier) @alias "." (identifier) @name)) @def.function
; 클래스 이름을 빼고 적은 생성자(`factory build(…)`, `new named(…)`)
((class_declaration name: (identifier) @alias body: (class_body (member_declaration (method_declaration signature: (method_signature [(factory_constructor_signature "factory" . (identifier) @name . (formal_parameter_list)) (constructor_signature "new" . (identifier) @name . (formal_parameter_list))])) @def.function))) (#not-eq? @alias @name))
((class_declaration name: (identifier) @alias body: (class_body (member_declaration (declaration [(redirecting_factory_constructor_signature "factory" . (identifier) @name . (formal_parameter_list)) (constructor_signature "new" . (identifier) @name . (formal_parameter_list)) (constant_constructor_signature "new" . (identifier) @name . (formal_parameter_list))]) @def.function))) (#not-eq? @alias @name))
(declaration (getter_signature "get" @getter name: (identifier) @name)) @def.function
