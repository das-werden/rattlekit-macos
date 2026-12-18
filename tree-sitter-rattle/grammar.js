/**
 * @file Rattle grammar for tree-sitter: Rust (tree-sitter-rust v0.24.0) plus Rattle's contracts.
 * @license Apache-2.0 (this file); vendor/tree-sitter-rust is MIT.
 *
 * Rattle is Anthropic's Rust dialect whose contracts and proofs are written in AnTT. On top of Rust
 * this grammar reads:
 * - clauses after a signature: `requires [name] { .. }`, `ensures* { .. }`, `always io { .. }`,
 *   `total_if`, `panics_only_if`, `canceled`, `spec`, `ghost name: { .. }`, `for 'label { .. }`,
 *   on functions, trait methods, foreign functions and closures;
 * - ghost fields (`ghost even: { .. }`), ghost members (`ghost Value = { .. };`) and ghost imports
 *   (`ghost { from .. use .. };`);
 * - `prove! { .. }`, `&pin mut`, `pin` fields, `final`/`asm` functions and named impls (`impl Ord for P as ByX`).
 * The text inside a clause's braces is one `antt_text` node, read by the compiler's own rules for
 * AnTT's comments and strings, so editors can inject the AnTT grammar into it.
 */

/// <reference types="tree-sitter-cli/dsl" />
// @ts-check

const rust = require('./vendor/tree-sitter-rust/grammar');

/** @param {RuleOrLiteral} sep @param {RuleOrLiteral} rule */
const sepBy1 = (sep, rule) => seq(rule, repeat(seq(sep, rule)));
/** @param {RuleOrLiteral} sep @param {RuleOrLiteral} rule */
const sepBy = (sep, rule) => optional(sepBy1(sep, rule));

module.exports = grammar(rust, {
  name: 'rattle',

  externals: ($, original) => {
    // Keep the error sentinel last, as the scanner's enum has it.
    const sentinel = original[original.length - 1];
    return [...original.slice(0, -1), $.antt_text, sentinel];
  },

  conflicts: ($, original) => [...original, [$.asm_function_item], [$.foreign_mod_item, $.function_modifiers]],

  rules: {
    // ---- Contracts --------------------------------------------------------------------------

    antt_block: $ => seq('{', optional($.antt_text), '}'),

    clause_keyword: _ => choice('requires', 'ensures', 'always', 'total_if', 'panics_only_if', 'canceled', 'spec'),

    contract_clause: $ => seq(
      field('keyword', $.clause_keyword),
      optional(field('raw', alias('*', $.raw_marker))),
      optional(field('name', $.identifier)),
      field('body', $.antt_block),
    ),

    ghost_parameter: $ => seq(
      'ghost',
      field('name', $.identifier),
      ':',
      field('body', $.antt_block),
    ),

    // `for 'label { .. }`, and `for "x86-64-v3" { .. }`: an asm fn's code for one processor.
    label_clause: $ => seq(
      'for',
      field('label', choice($.label, $.string_literal)),
      field('body', $.antt_block),
    ),

    // `asm fn name(..) -> T clauses`, whose code is in its `for "processor" { .. }` clauses, and
    // `safe fn` in a foreign block. `asm` and `safe` are no keywords, so code can still name a
    // variable or a function so.
    asm_function_item: $ => prec.dynamic(1, seq(
      optional($.visibility_modifier),
      field('marker', alias($.identifier, $.function_marker)),
      'fn',
      field('name', $.identifier),
      field('type_parameters', optional($.type_parameters)),
      field('parameters', $.parameters),
      optional(seq('->', field('return_type', $._type))),
      optional($.logic_clause),
      optional($.where_clause),
      choice(
        seq(repeat1(field('clause', $._clause)), optional(choice(field('body', $.block), ';'))),
        field('body', $.block),
        ';',
      ),
    )),

    // Levels: `fn f<level l>`, `impl<level m> Drop<m> for X`, `struct S<level l> logic l`.
    level_parameter: $ => seq('level', field('name', $.identifier)),

    logic_clause: $ => seq('logic', field('name', $.identifier)),

    type_parameters: $ => prec(1, seq(
      '<',
      sepBy1(',', seq(
        repeat($.attribute_item),
        choice(
          $.metavariable,
          $.type_parameter,
          $.lifetime_parameter,
          $.const_parameter,
          $.level_parameter,
        ),
      )),
      optional(','),
      '>',
    )),

    // `where l >= 1`: a lower bound on a level.
    level_bound: $ => seq(
      field('level', $.identifier),
      '>=',
      field('bound', choice($.integer_literal, $.identifier, seq($.identifier, '+', $.integer_literal), $.antt_block)),
    ),

    where_predicate: ($, original) => choice(
      original,
      $.logic_clause,
      $.level_bound,
      seq(field('left', choice($.function_type, $.unit_type)), field('bounds', $.trait_bounds)),
    ),

    // A foreign type (without `pub` it reads as an associated type): `pub type Token;` or `pub type String: Send;` in an extern block.
    foreign_type_item: $ => seq(
      $.visibility_modifier,
      'type',
      field('name', $._type_identifier),
      optional(field('bounds', $.trait_bounds)),
      ';',
    ),

    parameter: $ => seq(
      optional(choice($.mutable_specifier, alias('pin', $.pin_specifier))),
      field('pattern', choice($._pattern, $.self)),
      ':',
      field('type', $._type),
    ),

    let_declaration: ($, original) => choice(
      original,
      seq(
        'let',
        alias('pin', $.pin_specifier),
        optional($.mutable_specifier),
        field('pattern', $._pattern),
        optional(seq(':', field('type', $._type))),
        optional(seq('=', field('value', $._expression))),
        ';',
      ),
    ),

    // `async move requires { .. } { .. }`: an async block with clauses.
    async_block: $ => seq('async', optional('move'), repeat(field('clause', $._clause)), $.block),

    _expression_ending_with_block: ($, original) => choice(original, $.do_expression),

    foreign_mod_item: $ => seq(
      optional($.visibility_modifier),
      optional('unsafe'),
      $.extern_modifier,
      choice(';', field('body', $.declaration_list)),
    ),

    self_parameter: $ => seq(
      optional('&'),
      optional($.lifetime),
      optional(choice(
        seq(alias('pin', $.pin_specifier), choice($.mutable_specifier, 'const')),
        $.mutable_specifier,
        alias('pin', $.pin_specifier),
      )),
      $.self,
    ),

    struct_item: $ => seq(
      optional($.visibility_modifier),
      'struct',
      field('name', $._type_identifier),
      field('type_parameters', optional($.type_parameters)),
      optional($.logic_clause),
      choice(
        seq(
          optional($.where_clause),
          field('body', $.field_declaration_list),
        ),
        seq(
          field('body', $.ordered_field_declaration_list),
          optional($.where_clause),
          ';',
        ),
        seq(optional($.where_clause), ';'),
      ),
    ),

    trait_item: $ => seq(
      optional($.visibility_modifier),
      optional('unsafe'),
      'trait',
      field('name', $._type_identifier),
      field('type_parameters', optional($.type_parameters)),
      field('bounds', optional($.trait_bounds)),
      optional($.logic_clause),
      optional($.where_clause),
      field('body', $.declaration_list),
    ),

    ordered_field_declaration_list: $ => seq(
      '(',
      sepBy(',', seq(
        repeat($.attribute_item),
        optional($.visibility_modifier),
        optional(alias('pin', $.pin_specifier)),
        field('type', $._type),
      )),
      optional(','),
      ')',
    ),

    // `Fn<0>(&T) -> U`: a closure trait with a level.
    function_type: $ => seq(
      optional($.for_lifetimes),
      prec(15, seq(
        choice(
          seq(
            field('trait', choice($._type_identifier, $.scoped_type_identifier)),
            optional(field('type_arguments', $.type_arguments)),
          ),
          seq(optional($.function_modifiers), 'fn', optional(field('type_arguments', $.type_arguments))),
        ),
        field('parameters', $.parameters),
      )),
      optional(seq('->', field('return_type', $._type))),
    ),

    // Rules of a derive macro: `derive() (pattern) => { .. }`.
    macro_rule: $ => seq(
      optional(seq(field('kind', $.identifier), $.token_tree_pattern)),
      field('left', $.token_tree_pattern),
      '=>',
      field('right', $.token_tree),
    ),

    // `do { .. } finally { .. }`
    do_expression: $ => seq('do', field('body', $.block), 'finally', field('finally', $.block)),

    _clause: $ => choice($.contract_clause, $.ghost_parameter, $.label_clause),

    function_item: $ => seq(
      optional($.visibility_modifier),
      optional($.function_modifiers),
      'fn',
      field('name', choice($.identifier, $.metavariable)),
      field('type_parameters', optional($.type_parameters)),
      field('parameters', $.parameters),
      optional(seq('->', field('return_type', $._type))),
      optional($.logic_clause),
      optional($.where_clause),
      repeat(field('clause', $._clause)),
      field('body', $.block),
    ),

    function_signature_item: $ => seq(
      optional($.visibility_modifier),
      optional($.function_modifiers),
      'fn',
      field('name', choice($.identifier, $.metavariable)),
      field('type_parameters', optional($.type_parameters)),
      field('parameters', $.parameters),
      optional(seq('->', field('return_type', $._type))),
      optional($.logic_clause),
      optional($.where_clause),
      repeat(field('clause', $._clause)),
      ';',
    ),

    function_modifiers: $ => repeat1(choice(
      'async',
      'default',
      'const',
      'unsafe',
      'final',
      $.extern_modifier,
    )),

    closure_expression: $ => prec(-1, seq(
      optional('static'),
      optional('async'),
      optional('move'),
      field('parameters', $.closure_parameters),
      choice(
        seq(
          optional(seq('->', field('return_type', $._type))),
          repeat(field('clause', $._clause)),
          field('body', $.block),
        ),
        field('body', choice($._expression, '_')),
      ),
    )),

    // ---- Ghosts -----------------------------------------------------------------------------

    ghost_import: $ => seq('ghost', field('body', $.antt_block), ';'),

    ghost_item: $ => seq(
      optional($.visibility_modifier),
      'ghost',
      field('name', $.identifier),
      optional(seq(':', field('type', $.antt_block))),
      optional(seq('=', field('value', $.antt_block))),
      ';',
    ),

    _declaration_statement: ($, original) => choice(
      original,
      $.ghost_import,
      $.ghost_item,
      $.asm_function_item,
      $.foreign_type_item,
    ),

    field_declaration: $ => choice(
      seq(
        optional($.visibility_modifier),
        optional(alias('pin', $.pin_specifier)),
        field('name', $._field_identifier),
        ':',
        field('type', $._type),
      ),
      $.ghost_field,
    ),

    ghost_field: $ => seq(
      optional($.visibility_modifier),
      'ghost',
      field('name', $._field_identifier),
      ':',
      field('body', $.antt_block),
    ),

    // ---- prove! -----------------------------------------------------------------------------

    // One token, so that `prove(x)` still calls a function named `prove`.
    prove_expression: $ => seq(alias(token(prec(1, 'prove!')), 'prove!'), field('body', $.antt_block)),

    _expression_except_range: ($, original) => choice(original, $.prove_expression),

    // ---- Pinning and named impls --------------------------------------------------------------

    reference_type: $ => seq(
      '&',
      optional($.lifetime),
      optional(choice(
        seq(alias('pin', $.pin_specifier), choice($.mutable_specifier, 'const')),
        $.mutable_specifier,
      )),
      field('type', $._type),
    ),

    reference_expression: $ => prec(12, seq(
      '&',
      choice(
        seq('raw', choice('const', $.mutable_specifier)),
        seq(alias('pin', $.pin_specifier), choice('const', $.mutable_specifier)),
        optional($.mutable_specifier),
      ),
      field('value', $._expression),
    )),

    impl_item: $ => seq(
      optional($.visibility_modifier),
      optional('unsafe'),
      'impl',
      field('type_parameters', optional($.type_parameters)),
      optional(seq(
        optional('!'),
        field('trait', choice(
          $._type_identifier,
          $.scoped_type_identifier,
          $.generic_type,
        )),
        'for',
      )),
      field('type', $._type),
      optional(seq('as', field('impl_name', $.identifier))),
      optional($.logic_clause),
      optional($.where_clause),
      choice(field('body', $.declaration_list), ';'),
    ),

    // ---- Macros -----------------------------------------------------------------------------

    // AnTT's operators (≡, →, ×, ..) inside a macro's token trees.
    _non_special_token: ($, original) => choice(
      original,
      alias(/[^\x00-\x7F\p{L}\p{N}\s]+/, $.symbol),
    ),
  },
});
