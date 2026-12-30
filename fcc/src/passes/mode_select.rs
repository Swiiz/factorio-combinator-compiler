//! `mode_select`: fast (merged retain) vs safe (separate retain decider).
//!
//! Fast mode merges the retain logic into the first add decider. A variable
//! can vanish after a tick when its value is zero and no rule selects it, so
//! the safe mode (one extra decider) is chosen when the merged form diverges
//! from the safe form under simulation (and the divergence is confirmed by
//! the exact network evaluator).

use crate::codegen::Mode;
use crate::ir::Program;
use crate::pass::{Pass, PassCtx, VerboseMetric};
use crate::passes::build_machine;
use crate::sim;
use std::collections::HashMap;

pub struct ModeSelectPass;

impl Pass for ModeSelectPass {
    fn name(&self) -> &'static str {
        "mode_select"
    }
    fn tier(&self) -> u8 {
        5
    }
    fn run(&self, p: &mut Program, ctx: &mut PassCtx) {
        // an explicit request for safe mode is honoured as-is
        if p.ins.is_empty() || ctx.single || ctx.mode == Mode::Safe {
            return;
        }
        // Fast (merged retain) versus safe (separate retain decider). The two
        // differ only when a variable can vanish after a tick, so compare the
        // network against the interpreter over a short window and stop at the
        // first divergence.
        ctx.mode = Mode::Fast;
        let machine = match build_machine(p, ctx) {
            Ok(m) => m,
            Err(_) => return,
        };
        let pins: HashMap<String, i64> = machine
            .ports
            .ins
            .iter()
            .map(|(k, _)| (k.clone(), 0))
            .collect();
        // constant registers are written by the constant decider, which the
        // network needs a tick to latch; they are never a fast/safe difference
        let cmp_vars: Vec<&str> = machine
            .order
            .iter()
            .map(|s| s.as_str())
            .filter(|v| !machine.cregs.contains_key(*v))
            .collect();
        let a_idx: Vec<usize> = cmp_vars
            .iter()
            .map(|v| machine.order.iter().position(|o| o == *v).unwrap_or(0))
            .collect();
        let b_idx: Vec<usize> = a_idx.clone();
        const PROBE: u64 = 60;
        // Both simulators start from the same empty wire. The network reads the
        // wire one tick before this tick's deciders commit, so it settles one
        // tick behind: the network's state after `t` steps is the
        // interpreter's state after `t - 1` bundles. Compare lag-aligned by
        // running the interpreter one bundle behind the network.
        let mut fr = sim::fr_init(&machine, pins.clone(), PROBE);
        let mut st = sim::Wire::fresh(&machine);
        let mut same = true;
        sim::step(&machine, &mut st, &pins);
        for t in 0..PROBE {
            ctx.item(t as usize, PROBE as usize);
            sim::fr_slice(&mut fr, &machine, t + 1);
            sim::step(&machine, &mut st, &pins);
            let a = fr.var_all(&machine.order);
            let b = sim::state_all(&machine, &st);
            if a_idx.iter().zip(b_idx.iter()).any(|(x, y)| a[*x] != b[*y]) {
                same = false;
                break;
            }
        }
        if !same {
            ctx.mode = Mode::Safe;
            if let Ok(m2) = build_machine(p, ctx) {
                p.machine = Some(m2);
                p.mode_fast = false;
                ctx.stats.insert("mode_select.chosen".into(), "safe".into());
                if ctx.verbose {
                    ctx.verbose_event(
                        "mode_select",
                        ctx.step,
                        "retain-mode selection: fast (merged) form diverged under simulation → chose safe (separate retain decider)",
                        vec![
                            VerboseMetric { label: "mode chosen".into(), value: "safe".into(), highlight: true },
                            VerboseMetric { label: "simulation probes".into(), value: "60".into(), highlight: false },
                            VerboseMetric { label: "diverged".into(), value: "yes".into(), highlight: true },
                        ],
                        0,
                    );
                }
                return;
            }
        }
        p.mode_fast = true;
        p.machine = Some(machine);
        ctx.stats.insert("mode_select.chosen".into(), "fast".into());
        if ctx.verbose {
            ctx.verbose_event(
                "mode_select",
                ctx.step,
                "retain-mode selection: fast (merged) form matched the safe form under simulation → chose fast",
                vec![
                    VerboseMetric { label: "mode chosen".into(), value: "fast".into(), highlight: true },
                    VerboseMetric { label: "simulation probes".into(), value: "60".into(), highlight: false },
                    VerboseMetric { label: "diverged".into(), value: "no".into(), highlight: false },
                ],
                0,
            );
        }
    }
}
