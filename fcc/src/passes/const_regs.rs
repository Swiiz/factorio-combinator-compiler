//! `const_regs`: constant-register extraction.
//!
//! A register that is only incremented in the start-up prologue and
//! afterwards only compared against an input port (jgtv/jltv) has its value
//! baked into the constant combinator: it needs no p/q signals and no
//! arithmetic combinator.

use crate::ir::{Op, Program};
use crate::pass::{Pass, PassCtx, VerboseMetric};
use crate::passes::reindex;
use std::collections::{BTreeMap, HashSet};

pub fn is_port(prog: &Program, name: &str) -> bool {
    prog.ports.ins.iter().any(|(n, _)| n == name)
}

pub fn extract(prog: &mut Program) -> usize {
    let n = prog.ins.len();
    // prologue length: the leading run of inc instructions
    let mut l0 = 0;
    while l0 < n && matches!(prog.ins[l0], Op::Inc(_)) {
        l0 += 1;
    }
    let tick_vars = |i: usize| -> Vec<String> {
        if let Op::Tick(rules) = &prog.ins[i] {
            let mut s = vec![];
            for r in rules {
                s.push(r.x.clone());
                for l in &r.lits {
                    if let Some(x) = &l.x {
                        s.push(x.clone());
                    }
                }
            }
            s
        } else {
            vec![]
        }
    };
    let mut cand: HashSet<String> = HashSet::new();
    let mut bad: HashSet<String> = HashSet::new();
    let mut cnt: BTreeMap<String, i64> = BTreeMap::new();
    for (i, x) in prog.ins.iter().enumerate() {
        match x {
            Op::Tick(_) => {
                for v in tick_vars(i) {
                    bad.insert(v);
                }
            }
            Op::Jgtv { x, .. } | Op::Jltv { x, .. } => {
                if !is_port(prog, x) {
                    cand.insert(x.clone());
                }
            }
            Op::Inc(v) if i < l0 => {
                *cnt.entry(v.clone()).or_insert(0) += 1;
            }
            Op::Inc(v) | Op::Dec(v) => {
                bad.insert(v.clone());
            }
            _ => {}
        }
    }
    for o in &prog.ports.outs {
        bad.insert(o.v.clone());
    }
    for v in &prog.keep_vars {
        bad.insert(v.clone());
    }
    let mut cregs: BTreeMap<String, i64> = BTreeMap::new();
    for v in &cand {
        if !bad.contains(v) {
            cregs.insert(v.clone(), cnt.get(v).copied().unwrap_or(0));
        }
    }
    if cregs.is_empty() {
        return 0;
    }
    // remove the prologue incs of constant registers
    let mut removed = vec![false; n];
    for i in 0..l0 {
        if let Op::Inc(v) = &prog.ins[i] {
            if cregs.contains_key(v) {
                removed[i] = true;
            }
        }
    }
    reindex(prog, &removed);
    prog.cregs = cregs;
    cregs_len(&prog.cregs)
}

fn cregs_len(c: &BTreeMap<String, i64>) -> usize {
    c.len()
}

pub struct ConstRegsPass;

impl Pass for ConstRegsPass {
    fn name(&self) -> &'static str {
        "const_regs"
    }
    /// Tier 1: runs once after the asm IR has stabilised (the reference
    /// counts prologue increments on the fully optimized stream).
    fn tier(&self) -> u8 {
        1
    }
    fn run(&self, p: &mut Program, ctx: &mut PassCtx) {
        if p.ins.is_empty() || !p.cregs.is_empty() {
            return;
        }
        let k = extract(p);
        ctx.stats.insert("const_regs.count".into(), k.to_string());
        if ctx.verbose {
            ctx.verbose_event(
                "const_regs",
                ctx.step,
                &format!(
                    "extracted {} constant register{} into the prologue",
                    k,
                    if k == 1 { "" } else { "s" }
                ),
                vec![VerboseMetric {
                    label: "constant registers".into(),
                    value: k.to_string(),
                    highlight: k > 0,
                }],
                0,
            );
        }
    }
}
