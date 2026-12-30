//! `parse`: the frontend pass. Consumes `ctx.source` and fills the Program.

use crate::cfront;
use crate::ir::{Lang, Op, Program};
use crate::pass::{Pass, PassCtx, VerboseMetric};

pub struct ParsePass {
    pub lib: String,
}

impl Default for ParsePass {
    fn default() -> Self {
        ParsePass {
            lib: crate::STDLIB.to_string(),
        }
    }
}

impl Pass for ParsePass {
    fn name(&self) -> &'static str {
        "parse"
    }
    /// Required: the rest of the pipeline has nothing to work on without it.
    fn should_run(&self, _ctx: &PassCtx) -> bool {
        true
    }
    fn run(&self, p: &mut Program, ctx: &mut PassCtx) {
        let (src, lang) = match &ctx.source {
            Some(s) => s.clone(),
            None => return,
        };
        if !p.ins.is_empty() {
            return;
        }
        // the source lines are the unit: the frontend is line driven
        let n = src.lines().count().max(1);
        ctx.items(0, n);
        let prog = match lang {
            Lang::C => {
                let asm = match cfront::tick::ccomp(&src, &self.lib, ctx.fold_cap) {
                    Ok(a) => a,
                    Err(e) => {
                        ctx.log.push(("parse".into(), format!("error: {}", e)));
                        return;
                    }
                };
                // the C frontend emits one assembly line per source construct;
                // the second half of the budget is the IR parse
                let m = asm.lines().count().max(1);
                ctx.items(n / 2, n);
                let pr = crate::asm::parse(&asm);
                ctx.items(m, m);
                pr
            }
            Lang::Asm => {
                ctx.items(n / 2, n);
                let pr = crate::asm::parse(&src);
                ctx.items(n, n);
                pr
            }
        };
        match prog {
            Ok(mut pr) => {
                pr.src_name = "main".into();
                *p = pr;
                if ctx.verbose {
                    let ins = p.ins.len();
                    let order = p.order.len();
                    let ports_ins = p.ports.ins.len();
                    let ports_outs = p.ports.outs.len();
                    let tick_blocks = p.ins.iter().filter(|o| matches!(o, Op::Tick(_))).count();
                    ctx.verbose_event(
                        "parse",
                        ctx.step,
                        &format!("frontend parsed {} source line{} → {} instruction{}, {} tracked variable{}, {} input port{}, {} output port{}, {} tick block{}", n, if n == 1 { "" } else { "s" }, ins, if ins == 1 { "" } else { "s" }, order, if order == 1 { "" } else { "s" }, ports_ins, if ports_ins == 1 { "" } else { "s" }, ports_outs, if ports_outs == 1 { "" } else { "s" }, tick_blocks, if tick_blocks == 1 { "" } else { "s" }),
                        vec![
                            VerboseMetric { label: "source lines".into(), value: n.to_string(), highlight: false },
                            VerboseMetric { label: "instructions".into(), value: ins.to_string(), highlight: ins > 0 },
                            VerboseMetric { label: "tracked variables".into(), value: order.to_string(), highlight: order > 0 },
                            VerboseMetric { label: "input ports".into(), value: ports_ins.to_string(), highlight: ports_ins > 0 },
                            VerboseMetric { label: "output ports".into(), value: ports_outs.to_string(), highlight: ports_outs > 0 },
                            VerboseMetric { label: "tick blocks".into(), value: tick_blocks.to_string(), highlight: tick_blocks > 0 },
                        ],
                        0,
                    );
                }
            }
            Err(e) => {
                ctx.log.push(("parse".into(), format!("error: {}", e)));
                if ctx.verbose {
                    ctx.verbose_event(
                        "parse",
                        ctx.step,
                        &format!("frontend parse failed: {}", e),
                        vec![VerboseMetric {
                            label: "result".into(),
                            value: "parse error".into(),
                            highlight: false,
                        }],
                        0,
                    );
                }
            }
        }
    }
}
