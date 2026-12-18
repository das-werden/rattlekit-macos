; Highlights for .rt read with tree-sitter-rust. Contract clauses are not Rust, so they show as
; plain text until tree-sitter-rattle replaces this grammar.
(line_comment) @comment
(block_comment) @comment
(string_literal) @string
(raw_string_literal) @string
(char_literal) @string
(integer_literal) @number
(float_literal) @number
(boolean_literal) @boolean
(primitive_type) @type
(type_identifier) @type
(lifetime (identifier) @lifetime)
(attribute_item) @attribute
(inner_attribute_item) @attribute
(function_item name: (identifier) @function.definition)
(function_signature_item name: (identifier) @function.definition)
(call_expression function: (identifier) @function)
(call_expression function: (field_expression field: (field_identifier) @function.method))
(call_expression function: (scoped_identifier name: (identifier) @function))
(macro_invocation macro: (identifier) @function.special)
(field_identifier) @property
(self) @variable.special
[
  "as" "async" "await" "break" "const" "continue" "else" "enum" "extern" "fn" "for" "if" "impl"
  "in" "let" "loop" "match" "mod" "move" "pub" "ref" "return" "static" "struct" "trait" "type"
  "unsafe" "use" "where" "while" (mutable_specifier) (crate) (super)
] @keyword
((identifier) @keyword
 (#any-of? @keyword "requires" "ensures" "ghost" "always" "total_if" "panics_only_if" "canceled" "spec"))
["(" ")" "[" "]" "{" "}"] @punctuation.bracket
