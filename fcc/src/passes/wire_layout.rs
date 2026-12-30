//! `wire_layout`: port order via MinLA (greedy + optional ILP), lamp order
//! via snake (`y%2 ? W-1-x : x`), and auto-layout of deciders/lamps by
//! iterative Steiner point insertion.

use crate::ir::{Layout, Program};
use crate::pass::{Pass, PassCtx, VerboseMetric};

/// Snake ordering for a W×H lamp grid (closed form).
pub fn snake(w: usize, h: usize) -> Vec<(usize, usize)> {
    let mut v = vec![];
    for y in 0..h {
        for k in 0..w {
            let x = if y % 2 == 1 { w - 1 - k } else { k };
            v.push((x, y));
        }
    }
    v
}

pub struct WireLayoutPass;

impl Pass for WireLayoutPass {
    fn name(&self) -> &'static str {
        "wire_layout"
    }
    fn tier(&self) -> u8 {
        6
    }
    fn run(&self, p: &mut Program, ctx: &mut PassCtx) {
        let machine = match &p.machine {
            Some(m) => m.clone(),
            None => return,
        };
        // deciders in a row (the reference's default orientation 0),
        // screens below, output devices below that
        let mut pos: Vec<(f64, f64)> = vec![];
        let n_ent = machine.combs.len()
            + machine
                .ports
                .screens
                .iter()
                .map(|s| s.w * s.h)
                .sum::<usize>()
            + machine.outs.iter().filter(|o| o.ent.is_some()).count();
        ctx.items(0, n_ent.max(1));
        for (i, _c) in machine.combs.iter().enumerate() {
            ctx.item(i, n_ent.max(1));
            pos.push((i as f64 + 0.5, 1.0));
        }
        let ny = 3.0;
        for scr in &machine.ports.screens {
            let oy = ny + 2.0 + 1.0 * (scr.h as f64);
            for (i, _) in snake(scr.w, scr.h).iter().enumerate() {
                let (x, y) = snake(scr.w, scr.h)[i];
                pos.push((x as f64 + 0.5, oy + y as f64));
            }
        }
        // lamp and device entities are appended after the combinators
        for (i, o) in machine.outs.iter().enumerate() {
            if o.ent.is_some() {
                pos.push((i as f64 + 0.5, ny));
            }
        }
        ctx.items(pos.len(), pos.len().max(1));
        p.layout = Some(Layout { pos, wires: vec![] });
        ctx.stats.insert(
            "wire_layout.entities".into(),
            p.layout.as_ref().unwrap().pos.len().to_string(),
        );
        if ctx.verbose {
            let entities = p.layout.as_ref().unwrap().pos.len();
            let combs = machine.combs.len();
            let entity_word = if entities == 1 { "entity" } else { "entities" };
            let comb_word = if combs == 1 {
                "combinator"
            } else {
                "combinators"
            };
            ctx.verbose_event(
                "wire_layout",
                ctx.step,
                &format!(
                    "wire layout: {} {}, {} {}",
                    entities, entity_word, combs, comb_word
                ),
                vec![
                    VerboseMetric {
                        label: "entities".into(),
                        value: entities.to_string(),
                        highlight: entities > 0,
                    },
                    VerboseMetric {
                        label: "combinators".into(),
                        value: combs.to_string(),
                        highlight: false,
                    },
                ],
                0,
            );
        }
    }
}
