//! `fcc` - Factorio Combinator Compiler: the Factorio Combinator Inc. library.
//!
//! Compiles C/assembly source into Factorio 2.1 combinator blueprints. The
//! crate is `wasm32-unknown-unknown` compatible: it never touches the
//! filesystem or the terminal, and takes source text in / returns data out.

pub mod asm;
pub mod asmfmt;
pub mod bdd;
#[cfg(feature = "verify")]
pub mod bitvec;
pub mod blueprint;
pub mod bundle;
pub mod cfront;
pub mod codegen;
pub mod ir;
#[cfg(feature = "verify")]
pub mod miter;
pub mod opt;
pub mod pass;
pub mod passes;
pub mod pcpack;
pub mod pipeline;
#[cfg(feature = "verify")]
pub mod sat;
pub mod sigpool;
pub mod sim;
pub mod single;

/// IDE / visualization tooling: blueprint analysis, signal-flow graphs,
/// pass timelines. Only compiled with the `visuals` feature so the CLI and
/// other consumers don't carry dead code.
#[cfg(feature = "visuals")]
pub mod visuals;

/// The standard library (inlined at each call site).
pub const STDLIB: &str = include_str!("stdlib.c");

pub use pipeline::{compile_source, CompileOpts};

/// Version of the toolchain.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
