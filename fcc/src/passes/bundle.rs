//! `bundle`: schedule the instruction stream into one-tick bundles.
//!
//! The walk cuts at loop heads, conflicting inc/dec pairs, arm limits, tick
//! blocks and lane overflow.

use crate::bundle::{self, BundleOpts};
use crate::ir::Program;
use crate::pass::{Pass, PassCtx, VerboseMetric};

pub struct BundlePass;

impl Pass for BundlePass {
    fn name(&self) -> &'static str {
        "bundle"
    }
    fn tier(&self) -> u8 {
        2
    }
    /// Required: the rest of the pipeline has nothing to work on without it.
    fn should_run(&self, _ctx: &PassCtx) -> bool {
        true
    }
    fn run(&self, p: &mut Program, ctx: &mut PassCtx) {
        if p.ins.is_empty() {
            return;
        }
        crate::passes::trim_order(p);
        ctx.report(0.05, "Scheduling bundles");
        let opts = BundleOpts {
            ops_cap: 24,
            arms_cap: 5,
            lanes: ctx.lanes.max(1),
        };
        p.bundles = bundle::bundle(p, &opts);
        // the walk is a single opaque sweep over the instruction stream, so
        // the whole budget is consumed at once
        let ins = p.ins.len().max(1);
        ctx.items(ins, ins);
        ctx.stats
            .insert("bundle.count".into(), p.bundles.len().to_string());
        if ctx.verbose {
            let nb = p.bundles.len();
            let total_ops: usize = p.bundles.iter().map(|b| b.ops.len()).sum();
            let max_ops = p.bundles.iter().map(|b| b.ops.len()).max().unwrap_or(0);
            let total_arms: usize = p.bundles.iter().map(|b| b.arms.len()).sum();
            let lanes = ctx.lanes.max(1);
            ctx.verbose_event(
                "bundle",
                ctx.step,
                &format!("instruction stream scheduled into {} one-tick bundle{} ({} ops total, {} lanes)", nb, if nb == 1 { "" } else { "s" }, total_ops, lanes),
                vec![
                    VerboseMetric { label: "bundles".into(), value: nb.to_string(), highlight: nb > 1 },
                    VerboseMetric { label: "total ops".into(), value: total_ops.to_string(), highlight: total_ops > 0 },
                    VerboseMetric { label: "max ops per bundle".into(), value: max_ops.to_string(), highlight: max_ops > 0 },
                    VerboseMetric { label: "total arms".into(), value: total_arms.to_string(), highlight: false },
                    VerboseMetric { label: "lanes".into(), value: lanes.to_string(), highlight: lanes > 1 },
                ],
                0,
            );
        }
    }
}
