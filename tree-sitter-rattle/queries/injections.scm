; The text in a contract's braces is AnTT. Its grammar ships with AnTT (antt/editors/tree-sitter),
; and rattlekit keeps a copy in tree-sitter-antt/.
((antt_text) @injection.content
 (#set! injection.language "antt"))

; Macro bodies are Rattle.
((macro_invocation
  (token_tree) @injection.content)
 (#set! injection.language "rattle")
 (#set! injection.include-children))

((macro_rule
  (token_tree) @injection.content)
 (#set! injection.language "rattle")
 (#set! injection.include-children))
