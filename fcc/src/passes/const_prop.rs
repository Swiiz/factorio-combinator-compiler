//! `const_prop`: forward constant/zero dataflow; folds branches whose
//! condition is known at compile time.

use crate::ir::Program;
use crate::opt::{self, FOLD};
use crate::pass::{Pass, PassCtx, VerboseMetric};

pub struct ConstPropPass;

impl Pass for ConstPropPass {
    fn name(&self) -> &'static str {
        "const_prop"
    }
    fn run(&self, p: &mut Program, ctx: &mut PassCtx) {
        if p.ins.is_empty() {
            return;
        }
        let before = p.ins.len();
        let out_live = opt::default_out_live(p);
        ctx.out_live = out_live.clone();
        let (next, _) = opt::peephole_round(p, FOLD, &out_live);
        *p = next;
        let after = p.ins.len();
        if ctx.verbose {
            let removed = before.saturating_sub(after);
            ctx.verbose_event(
                "const_prop",
                ctx.step,
                &format!(
                    "folded compile-time constants; removed {} instruction{}",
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
                        label: "constants folded".into(),
                        value: removed.to_string(),
                        highlight: removed > 0,
                    },
                ],
                0,
            );
        }
    }
}
