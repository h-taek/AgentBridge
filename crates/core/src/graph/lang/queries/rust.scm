(function_item name: (identifier) @name) @def.function
(function_signature_item name: (identifier) @name) @def.function
(struct_item name: (type_identifier) @name) @def.struct
(union_item name: (type_identifier) @name) @def.struct
(enum_item name: (type_identifier) @name) @def.enum
(trait_item name: (type_identifier) @name body: (_) @ext) @def.interface
(type_item name: (type_identifier) @name type: (_) @alias) @def.type
(macro_definition name: (identifier) @name) @def.macro
(impl_item type: (_) @name) @scope
(mod_item name: (identifier) @name body: (_)) @space
(impl_item trait: (_) @extends)
((attribute_item (attribute (identifier) @_derive arguments: (token_tree (identifier) @extends))) (#eq? @_derive "derive"))

(call_expression function: (identifier) @call)
(call_expression function: (scoped_identifier path: (_) @recv name: (identifier) @call))
(call_expression function: (field_expression value: (_) @recv field: (field_identifier) @call))
(call_expression function: (generic_function function: (identifier) @call))
(call_expression function: (generic_function function: (scoped_identifier path: (_) @recv name: (identifier) @call)))
(call_expression function: (generic_function function: (field_expression value: (_) @recv field: (field_identifier) @call)))
(macro_invocation macro: (identifier) @call)
; 매크로 인자 안은 구문으로 나뉘지 않는다. 이름 뒤에 괄호가 오는 것을 호출로 본다.
(token_tree (identifier) @call.token . (token_tree "("))
(token_tree ["." "::"] . (primitive_type) @call.token . (token_tree "("))
(token_tree (identifier) @call.token . "::" . "<")

(use_declaration) @import
(extern_crate_declaration) @import
(mod_item name: (identifier) !body) @import

; 값의 흐름
(let_declaration pattern: (identifier) @var type: (_)? @type value: (_)? @value)
; `Some`·`Ok`를 벗긴 이름은 안에 든 것이다.
((let_declaration pattern: (tuple_struct_pattern type: (_) @_w . [(identifier) @var (ref_pattern [(identifier) @var (mut_pattern (identifier) @var)]) (mut_pattern (identifier) @var)] .) value: (_) @value.inner) (#match? @_w "^(Some|Ok)$"))
((let_declaration pattern: (tuple_struct_pattern type: (_) @_w . [(identifier) @var (ref_pattern [(identifier) @var (mut_pattern (identifier) @var)]) (mut_pattern (identifier) @var)] .) value: (_) @value.err) (#eq? @_w "Err"))
((match_expression value: (_) @value.inner body: (match_block (match_arm pattern: (match_pattern (tuple_struct_pattern type: (_) @_w . [(identifier) @var (ref_pattern [(identifier) @var (mut_pattern (identifier) @var)]) (mut_pattern (identifier) @var)] .))))) (#match? @_w "^(Some|Ok)$"))
((match_expression value: (_) @value.err body: (match_block (match_arm pattern: (match_pattern (tuple_struct_pattern type: (_) @_w . [(identifier) @var (ref_pattern [(identifier) @var (mut_pattern (identifier) @var)]) (mut_pattern (identifier) @var)] .))))) (#eq? @_w "Err"))
((let_condition pattern: (tuple_struct_pattern type: (_) @_w . [(identifier) @var (ref_pattern [(identifier) @var (mut_pattern (identifier) @var)]) (mut_pattern (identifier) @var)] .) value: (_) @value.inner) (#match? @_w "^(Some|Ok)$"))
((let_condition pattern: (tuple_struct_pattern type: (_) @_w . [(identifier) @var (ref_pattern [(identifier) @var (mut_pattern (identifier) @var)]) (mut_pattern (identifier) @var)] .) value: (_) @value.err) (#eq? @_w "Err"))
(assignment_expression left: (identifier) @assign right: (_) @value)
(static_item name: (identifier) @var type: (_) @type)
(const_item name: (identifier) @var type: (_) @type)
(for_expression pattern: (identifier) @var value: (_) @value.each)
(parameter pattern: (_) @param type: (_) @type)
(closure_parameters (identifier) @param)
(field_declaration name: (field_identifier) @field type: (_) @type)
(function_item return_type: (_) @returns)
(function_signature_item return_type: (_) @returns)
(return_expression (_) @ret)
; 튜플 구조체의 첫 칸은 `x.0`이다.
(struct_item body: (ordered_field_declaration_list . type: (_) @field.first))
(struct_item body: (ordered_field_declaration_list . (visibility_modifier) . type: (_) @field.first))
(let_declaration pattern: (tuple_pattern) @vars value: (_) @values)
(let_declaration pattern: (tuple_struct_pattern type: (identifier) (tuple_pattern) @vars) value: (_) @values)
(for_expression pattern: (tuple_pattern (identifier) @var.part) value: (_) @value.each)
(closure_parameters (tuple_pattern (identifier) @param.part))
(closure_parameters (reference_pattern (identifier) @param))
(closure_parameters (reference_pattern (tuple_pattern (identifier) @param.part)))
(macro_invocation macro: (scoped_identifier path: (_) @recv name: (identifier) @call))
(parameter pattern: "_" @param type: (_) @type)
(call_expression function: (call_expression) arguments: (arguments) @call.result)
(struct_expression name: (_) @store.of body: (field_initializer_list (field_initializer field: (field_identifier) @store value: (identifier) @store.value)))
(call_expression function: (parenthesized_expression (field_expression value: (_) @recv field: (field_identifier) @call)))
(function_item body: (block [(identifier) (closure_expression)] @ret .))
(assignment_expression left: (field_expression value: (_) @store.of field: (field_identifier) @store) right: (_) @store.value)
; 값을 만드는 것
(struct_expression name: (type_identifier) @call)
(struct_expression name: (scoped_type_identifier path: (_) @recv name: (type_identifier) @call))
(struct_expression name: (generic_type_with_turbofish type: (type_identifier) @call))
(associated_type name: (type_identifier) @name bounds: (trait_bounds . (_) @alias)) @def.type
(trait_item bounds: (trait_bounds [(type_identifier) (scoped_type_identifier) (generic_type)] @extends))
