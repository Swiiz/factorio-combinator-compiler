//! `single`: build the one-combinator machine.
//!
//! Destroys the multi-decider layout and replaces it with one main decider
//! that updates the variables *and* advances the program counter. Only valid
//! when every bundle performs at most one `+1` update per signal per tick â€”
//! the invariant the one-lane bundler maintains (the pipeline forces
//! `lanes = 1` and disables run fusion in single mode). Variables that need one
//! signal and can go down get small deciders of their own.

use crate::ir::Program;
use crate::pass::{Pass, PassCtx, VerboseMetric};
use crate::single;

pub struct SinglePass;

impl Pass for SinglePass {
    fn name(&self) -> &'static str {
        "single"
    }
    fn tier(&self) -> u8 {
        3
    }
    /// Only in single-combinator mode: otherwise the multi-decider machine
    /// built later is the one that ships.
    fn should_run(&self, ctx: &PassCtx) -> bool {
        ctx.single
    }
    fn run(&self, p: &mut Program, ctx: &mut PassCtx) {
        if p.bundles.is_empty() || p.ins.is_empty() {
            return;
        }
        ctx.items(0, p.bundles.len());
        let attempt = |qualities: bool| {
            single::compile_single(
                p,
                &p.bundles,
                &single::SingleOpts {
                    // PC signals are always live (they are the program
                    // counter), so no variable may share one: no packing.
                    pack: false,
                    matching: ctx.matching,
                    qualities,
                    rom_runtime: ctx.rom_runtime,
                },
            )
        };
        let mut built = attempt(ctx.qualities);
        // the single backend needs two signals per bundle, so large programs
        // only fit once quality variants widen the pool
        if !ctx.qualities && matches!(&built, Err(e) if e.contains("too many signals")) {
            built = attempt(true);
            if built.is_ok() {
                ctx.qualities = true;
                ctx.stats.insert("qualities.auto".into(), "yes".into());
            }
        }
        match built {
            Ok(m) => {
                // capture metrics before the machine is moved into the program
                let combs = m.combs.len();
                let roms = m.combs.iter().filter(|c| c.rom).count();
                let deciders = combs - roms;
                let signals = m.dict.len();
                let bundles = m.bundles.len();
                p.machine = Some(m);
                // record the shape only when this pass actually produced the
                // machine, so the stat is not left over from a previous run
                ctx.stats.remove("multi.deciders");
                ctx.stats
                    .insert("single.deciders".into(), deciders.to_string());
                ctx.items(p.bundles.len(), p.bundles.len());
                if ctx.verbose {
                    ctx.verbose_event(
                        "single",
                        ctx.step,
                        &format!("single-combinator machine: {} decider{} ({} ROM lookup), {} signal{}, {} bundle{}", deciders, if deciders == 1 { "" } else { "s" }, roms, signals, if signals == 1 { "" } else { "s" }, bundles, if bundles == 1 { "" } else { "s" }),
                        vec![
                            VerboseMetric { label: "deciders".into(), value: deciders.to_string(), highlight: true },
                            VerboseMetric { label: "ROM deciders".into(), value: roms.to_string(), highlight: roms > 0 },
                            VerboseMetric { label: "signals".into(), value: signals.to_string(), highlight: signals > 0 },
                            VerboseMetric { label: "bundles".into(), value: bundles.to_string(), highlight: false },
                        ],
                        0,
                    );
                }
            }
            Err(e) => {
                ctx.log.push(("single".into(), format!("error: {}", e)));
                // fall back to the multi-combinator backend: clearing the flag
                // re-enables the later passes that verify and finish it
                ctx.single = false;
                ctx.stats.insert("single.fallback".into(), e.clone());
                ctx.stats.remove("single.deciders");
                if ctx.verbose {
                    ctx.verbose_event(
                        "single",
                        ctx.step,
                        &format!("single-combinator backend declined: {}", e),
                        vec![VerboseMetric {
                            label: "result".into(),
                            value: "declined (falling back to multi-decider)".into(),
                            highlight: false,
                        }],
                        0,
                    );
                }
            }
        }
    }
}
