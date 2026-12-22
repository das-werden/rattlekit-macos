//! The shared core of rattle-ls and rattle-lint.
//!
//! - [`lexer`] and [`outline`]: a forgiving reader of `.rt` files (items, contracts, bodies).
//! - [`compiler`]: reads what the Rattle compiler prints, including open proof goals.
//! - [`goals`]: finds where on its line a goal comes from.
//! - [`project`]: finds a file's Bazel module, package and crate rule, and the commands that check it.
//! - [`starlark`]: the plain calls of a BUILD file, for guesses that need no Bazel.
//! - [`bazel`]: what Bazel itself says: a package's crates, what a run made, the options of a check.
//! - [`modules`]: the files that a crate's `mod`s lead to, and what each `cfg` keeps.
//! - [`coverage`]: which functions a finished check proved, and why another isn't among them.
//! - [`snapshot`]: whether the files that a proof rests on are still what they were.
//! - [`diagnostics`]: turns a compiler report into ranges in files.
//! - [`names`]: the compiler's names for functions, as in its goals and `--only`.
//! - [`scratch`]: private temporary folders.
//! - [`signature`]: a function's parameters and result, from its signature's text.
//! - [`stdlib`]: a snapshot of Rattle's library, for editors with no Rattle checkout.
//! - [`symbols`]: `\\name` input for the Unicode signs that AnTT uses.

pub mod bazel;
pub mod compiler;
pub mod coverage;
pub mod diagnostics;
pub mod goals;
pub mod lexer;
pub mod lint;
pub mod modules;
pub mod names;
pub mod outline;
pub mod project;
pub mod scratch;
pub mod signature;
pub mod snapshot;
pub mod starlark;
pub mod stdlib;
pub mod symbols;
