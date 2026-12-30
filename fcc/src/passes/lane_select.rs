//! `lane_select`: confirm the requested lane count.
//!
//! The bundler already scheduled the instruction stream for the requested
//! number of lanes, so this pass builds the machine at exactly that count and
//! records it. The signal budget is enforced once, on the finished machine, by
//! `pipeline::compile_source`.

use crate::ir::Program;
use crate::pass::{Pass, PassCtx, VerboseMetric};
use crate::passes::build_machine;

#[derive(Default)]
pub struct LaneSelectPass;

impl Pass for LaneSelectPass {
    fn name(&self) -> &'static str {
        "lane_select"
    }
    fn tier(&self) -> u8 {
        5
    }
    fn run(&self, p: &mut Program, ctx: &mut PassCtx) {
        if p.ins.is_empty() || ctx.single {
            return;
        }
        let lanes = ctx.lanes.max(1);
        ctx.item(0, 1);
        p.lanes = lanes;
        if let Ok(m) = build_machine(p, ctx) {
            p.machine = Some(m);
        }
        ctx.stats
            .insert("lane_select.lanes".into(), lanes.to_string());
        if ctx.verbose {
            ctx.verbose_event(
                "lane_select",
                ctx.step,
                &format!(
                    "building for {} lane{}",
                    lanes,
                    if lanes == 1 { "" } else { "s" }
                ),
                vec![VerboseMetric {
                    label: "lanes".into(),
                    value: lanes.to_string(),
                    highlight: lanes > 1,
                }],
                0,
            );
        }
    }
}
