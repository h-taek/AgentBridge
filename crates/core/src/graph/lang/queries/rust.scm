(function_item name: (identifier) @name) @def.function
(function_signature_item name: (identifier) @name) @def.function
(struct_item name: (type_identifier) @name) @def.struct
(union_item name: (type_identifier) @name) @def.struct
(enum_item name: (type_identifier) @name) @def.enum
(trait_item name: (type_identifier) @name) @def.interface
(type_item name: (type_identifier) @name) @def.type
(macro_definition name: (identifier) @name) @def.macro
(impl_item type: (type_identifier) @name) @scope
(impl_item type: (generic_type type: (type_identifier) @name)) @scope
(impl_item trait: (_) @extends)

(call_expression function: (identifier) @call)
(call_expression function: (scoped_identifier path: (_) @recv name: (identifier) @call))
(call_expression function: (field_expression value: (_) @recv field: (field_identifier) @call))
(call_expression function: (generic_function function: (identifier) @call))
(call_expression function: (generic_function function: (scoped_identifier path: (_) @recv name: (identifier) @call)))
(call_expression function: (generic_function function: (field_expression value: (_) @recv field: (field_identifier) @call)))
(macro_invocation macro: (identifier) @call)
; 매크로 인자 안은 구문으로 나뉘지 않는다. 이름 뒤에 괄호가 오는 것을 호출로 본다.
(token_tree (identifier) @call.token . (token_tree "("))

(use_declaration) @import
(mod_item name: (identifier) !body) @import
