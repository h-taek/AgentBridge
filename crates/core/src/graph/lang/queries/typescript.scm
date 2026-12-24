(abstract_class_declaration name: (_) @name) @def.class
(interface_declaration name: (_) @name) @def.interface
(enum_declaration name: (_) @name) @def.enum
(type_alias_declaration name: (_) @name) @def.type
(class_heritage (extends_clause value: (_) @extends))
(class_heritage (implements_clause (_) @extends))
(extends_type_clause (_) @extends)
