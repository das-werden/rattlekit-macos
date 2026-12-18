; Scopes, definitions and references, for editors that color by them.

[
  (function_item)
  (asm_function_item)
  (closure_expression)
  (block)
  (impl_item)
  (trait_item)
  (mod_item)
] @local.scope

(parameter pattern: (identifier) @local.definition)
(closure_parameters (identifier) @local.definition)
(let_declaration pattern: (identifier) @local.definition)
(for_expression pattern: (identifier) @local.definition)
(ghost_parameter name: (identifier) @local.definition)
(function_item name: (identifier) @local.definition)
(type_parameters (type_parameter name: (type_identifier) @local.definition))
(level_parameter name: (identifier) @local.definition)

(identifier) @local.reference
