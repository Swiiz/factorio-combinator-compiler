//! `dce`: dead code elimination — unreachable instructions, dead
//! increments/decrements and decrements of provably-zero registers.

use crate::ir::Program;
use crate::opt::{self, BR_OPS, DEAD, DEC0};
use crate::pass::{Pass, PassCtx, VerboseMetric};

pub struct DcePass;

impl Pass for DcePass {
    fn name(&self) -> &'static str {
        "dce"
    }
    fn run(&self, p: &mut Program, ctx: &mut PassCtx) {
        if p.ins.is_empty() {
            return;
        }
        let before = p.ins.len();
        let out_live = if ctx.out_live.is_empty() {
            opt::default_out_live(p)
        } else {
            ctx.out_live.clone()
        };
        let (next, _) = opt::peephole_round(p, BR_OPS | DEAD | DEC0, &out_live);
        *p = next;
        let after = p.ins.len();
        if ctx.verbose {
            let removed = before.saturating_sub(after);
            ctx.verbose_event(
                "dce",
                ctx.step,
                &format!(
                    "eliminated dead code; removed {} instruction{}",
                    removed,
                    if removed == 1 { "" } else { "s" }
                ),
                vec![
                    VerboseMetric {
                        label: "instructions before".into(),
                        value: before.to_string(),
                        highlight: false,
                    },
                    VerboseMetric {
                        label: "instructions after".into(),
                        value: after.to_string(),
                        highlight: removed > 0,
                    },
                    VerboseMetric {
                        label: "instructions removed".into(),
                        value: removed.to_string(),
                        highlight: removed > 0,
                    },
                ],
                0,
            );
        }
    }
}
