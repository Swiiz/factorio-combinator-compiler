//! IDE / visualization tooling for `fcc`.
//!
//! This module is only compiled with the `visuals` feature so that the CLI
//! and other consumers don't carry dead code. It provides:
//!
//! - `blueprint`: structural analysis of a compiled Factorio blueprint JSON
//!   (entity counts, combinator types, signal usage, wire topology).
//! - `machine`: signal-flow and layout analysis of the compiled `Machine`.
//! - `pass_timeline`: structured breakdown of verbose pass events for the
//!   IDE's performance / pass-analysis view.

pub mod blueprint;
pub mod machine;
pub mod pass_timeline;

pub use blueprint::BlueprintAnalysis;
pub use machine::MachineAnalysis;
pub use pass_timeline::PassTimelineReport;
