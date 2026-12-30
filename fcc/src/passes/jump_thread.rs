//! `jump_thread`: jump-chain threading, jump-to-next elimination and
//! jz/jnz inversion over the resulting fallthrough.

use crate::ir::Program;
use crate::opt::{self, INVERT, THREAD};
use crate::pass::{Pass, PassCtx, VerboseMetric};

pub struct JumpThreadPass;

impl Pass for JumpThreadPass {
    fn name(&self) -> &'static str {
        "jump_thread"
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
        let (next, _) = opt::peephole_round(p, THREAD | INVERT, &out_live);
        *p = next;
        if ctx.verbose {
            let after = p.ins.len();
            ctx.verbose_event(
                "jump_thread",
                ctx.step,
                &format!("jump-chain threading; instructions {} → {}", before, after),
                vec![
                    VerboseMetric {
                        label: "instructions before".into(),
                        value: before.to_string(),
                        highlight: false,
                    },
                    VerboseMetric {
                        label: "instructions after".into(),
                        value: after.to_string(),
                        highlight: before > after,
                    },
                ],
                0,
            );
        }
    }
}
