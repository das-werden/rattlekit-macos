//! The shared core of rattle-ls and rattle-lint.
//!
//! - [`lexer`] and [`outline`]: a forgiving reader of `.rt` files (items, contracts, bodies).
//! - [`compiler`]: reads what the Rattle compiler prints, including open proof goals.
//! - [`goals`]: finds where on its line a goal comes from.
//! - [`project`]: finds a file's Bazel module, package and crate rule, and the commands that check it.
//! - [`diagnostics`]: turns a compiler report into ranges in files.

pub mod compiler;
pub mod diagnostics;
pub mod goals;
pub mod lexer;
pub mod lint;
pub mod outline;
pub mod project;
