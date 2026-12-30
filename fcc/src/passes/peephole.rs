//! `peephole_dp`: superoptimizer dictionary rewrite driven by dynamic
//! programming.
//!
//! `dp[i] = min over patterns P matching at i of cost(P) + dp[i + len(P)]`.
//! The pattern dictionary is extensible: `Vec<(Pattern, Vec<Op>)>`. Every
//! rewrite is semantics preserving (and each pair is checked with
//! `varisat` in the unit tests).

use crate::ir::{Op, Program};
use crate::pass::{Pass, PassCtx, VerboseMetric};
use std::collections::HashSet;

/// A matcher over the instruction window at position i.
#[derive(Clone)]
pub enum Pattern {
    /// k >= 2 increments of the same variable, no jump target inside
    IncRun,
    /// inc x; dec x of the same variable
    IncDec,
    /// add x a; add x b  (or add; inc)  -> add x (a+b)
    AddAdd,
    /// add x a; dec x with a >= 1 -> add x (a-1)
    AddDec,
    /// jmp to the next instruction
    JmpNext,
    /// jz/jnz x, i+2 ; jmp L  ->  inverted conditional jump to L
    CondInvert,
    /// jz x; dec x; jmp back  (clear/restore loop, x dead after)
    ClearRestore1,
    /// jz x; dec x; inc y; jmp back (x and y dead after)
    ClearRestore2,
}

/// The default dictionary (extensible by researchers).
pub fn dictionary() -> Vec<(Pattern, Vec<Op>)> {
    use Pattern::*;
    vec![
        (IncRun, vec![]),
        (IncDec, vec![]),
        (AddAdd, vec![]),
        (AddDec, vec![]),
        (JmpNext, vec![]),
        (CondInvert, vec![]),
        (ClearRestore1, vec![]),
        (ClearRestore2, vec![]),
    ]
}

/// Jump targets (any instruction that is the target of a jump).
fn targets(prog: &Program) -> HashSet<usize> {
    let n = prog.ins.len();
    let mut t = HashSet::new();
    for (i, op) in prog.ins.iter().enumerate() {
        let tt = match op {
            Op::Jmp(t2) => Some(*t2),
            Op::Jz(_, t2)
            | Op::Jnz(_, t2)
            | Op::JPin(_, t2)
            | Op::JnPin(_, t2)
            | Op::Jgtv { t: t2, .. }
            | Op::Jltv { t: t2, .. } => Some(*t2),
            _ => None,
        };
        if let Some(t2) = tt {
            if t2 < n {
                t.insert(t2);
            }
        }
        let _ = i;
    }
    t
}

/// Try to match a pattern at position i; returns the window length and the
/// replacement instructions.
fn match_at(
    prog: &Program,
    tg: &HashSet<usize>,
    i: usize,
    pat: &Pattern,
    out_live: &HashSet<String>,
    live_in: &[HashSet<String>],
    lanes: u32,
) -> Option<(usize, Vec<Op>)> {
    let n = prog.ins.len();
    let inner_ok = |len: usize| -> bool {
        // no instruction strictly inside the window may be a jump target
        (1..len).all(|d| !tg.contains(&(i + d)))
    };
    let live_at = |j: usize, v: &str| {
        out_live.contains(v) || (j < n && live_in.get(j).map(|s| s.contains(v)).unwrap_or(false))
    };
    match pat {
        Pattern::IncRun => {
            // Fusing an increment run into a stepped add costs one extra lane
            // (decider), so it only pays off with at least two lanes.
            if lanes < 2 {
                return None;
            }
            if !matches!(prog.ins[i], Op::Inc(_)) {
                return None;
            }
            let x = if let Op::Inc(v) = &prog.ins[i] {
                v.clone()
            } else {
                unreachable!()
            };
            let mut len = 1;
            while i + len < n {
                if let Op::Inc(v) = &prog.ins[i + len] {
                    if *v == x && !tg.contains(&(i + len)) {
                        len += 1;
                        continue;
                    }
                }
                break;
            }
            if len < 2 {
                return None;
            }
            Some((len, vec![Op::Add(x, len as i64)]))
        }
        Pattern::IncDec => {
            if i + 1 >= n {
                return None;
            }
            if let (Op::Inc(a), Op::Dec(b)) = (&prog.ins[i], &prog.ins[i + 1]) {
                if a == b && !tg.contains(&(i + 1)) {
                    return Some((2, vec![]));
                }
            }
            None
        }
        Pattern::AddAdd => {
            if i + 1 >= n {
                return None;
            }
            if let (Op::Add(a, x), Op::Add(b, y)) = (&prog.ins[i], &prog.ins[i + 1]) {
                if a == b && *x + *y > 0 && !tg.contains(&(i + 1)) {
                    return Some((2, vec![Op::Add(a.clone(), x + y)]));
                }
            }
            if let (Op::Add(a, x), Op::Inc(b)) = (&prog.ins[i], &prog.ins[i + 1]) {
                if a == b && !tg.contains(&(i + 1)) {
                    return Some((2, vec![Op::Add(a.clone(), x + 1)]));
                }
            }
            if let (Op::Inc(a), Op::Add(b, y)) = (&prog.ins[i], &prog.ins[i + 1]) {
                if a == b && !tg.contains(&(i + 1)) {
                    return Some((2, vec![Op::Add(a.clone(), y + 1)]));
                }
            }
            None
        }
        Pattern::AddDec => {
            if i + 1 >= n {
                return None;
            }
            if let (Op::Add(a, x), Op::Dec(b)) = (&prog.ins[i], &prog.ins[i + 1]) {
                if a == b && *x >= 1 && !tg.contains(&(i + 1)) {
                    return Some((
                        2,
                        if *x > 1 {
                            vec![Op::Add(a.clone(), x - 1)]
                        } else {
                            vec![]
                        },
                    ));
                }
            }
            None
        }
        Pattern::JmpNext => {
            if let Op::Jmp(t) = &prog.ins[i] {
                if *t == i + 1 {
                    return Some((1, vec![]));
                }
            }
            None
        }
        Pattern::CondInvert => {
            if i + 1 >= n {
                return None;
            }
            let (v, t, zero) = match &prog.ins[i] {
                Op::Jz(v, t) => (v.clone(), *t, true),
                Op::Jnz(v, t) => (v.clone(), *t, false),
                _ => return None,
            };
            if let Op::Jmp(z) = &prog.ins[i + 1] {
                if t == i + 2 {
                    let nop = if zero { Op::Jnz(v, *z) } else { Op::Jz(v, *z) };
                    return Some((2, vec![nop]));
                }
            }
            None
        }
        Pattern::ClearRestore1 => {
            if i + 2 >= n {
                return None;
            }
            if let Op::Jz(v, t) = &prog.ins[i] {
                if let (Op::Dec(w), Op::Jmp(z)) = (&prog.ins[i + 1], &prog.ins[i + 2]) {
                    if *w == *v && *z == i && *t == i + 3 && !live_at(i + 3, v) {
                        return Some((3, vec![]));
                    }
                }
            }
            None
        }
        Pattern::ClearRestore2 => {
            if i + 3 >= n {
                return None;
            }
            if let Op::Jz(v, t) = &prog.ins[i] {
                if let (Op::Dec(w), Op::Inc(u)) = (&prog.ins[i + 1], &prog.ins[i + 2]) {
                    if let Op::Jmp(z) = &prog.ins[i + 3] {
                        if *w == *v
                            && *u != *v
                            && *z == i
                            && *t == i + 4
                            && !live_at(i + 4, v)
                            && !live_at(i + 4, u)
                        {
                            return Some((4, vec![]));
                        }
                    }
                }
            }
            None
        }
    }
    .filter(|(len, _)| inner_ok(*len))
}

/// Cost of a rewrite (weighted): fewer instructions and fewer taken branches.
fn cost(ops: &[Op]) -> u64 {
    let mut c = 0;
    for o in ops {
        c += match o {
            Op::Nop => 1,
            Op::Inc(_) | Op::Dec(_) | Op::Add(..) => 1,
            Op::Jmp(_) => 2,
            Op::Jz(..)
            | Op::Jnz(..)
            | Op::JPin(..)
            | Op::JnPin(..)
            | Op::Jgtv { .. }
            | Op::Jltv { .. } => 3,
            _ => 1,
        };
    }
    c
}

/// Run the DP over the instruction stream. Returns (removed flags, replacements).
pub fn dp_rewrite(
    prog: &Program,
    out_live: &HashSet<String>,
    live_in: &[HashSet<String>],
    lanes: u32,
) -> Option<Vec<(usize, usize, Vec<Op>)>> {
    let n = prog.ins.len();
    let tg = targets(prog);
    let dict = dictionary();
    const INF: u64 = u64::MAX / 4;
    let mut dp = vec![INF; n + 1];
    let mut choice: Vec<Option<(usize, usize, Vec<Op>)>> = vec![None; n + 1];
    dp[n] = 0;
    for i in (0..n).rev() {
        // no rewrite at i
        let mut best = 1 + dp[i + 1];
        let mut best_choice: Option<(usize, usize, Vec<Op>)> = None;
        for (pi, (pat, _)) in dict.iter().enumerate() {
            if let Some((len, out)) = match_at(prog, &tg, i, pat, out_live, live_in, lanes) {
                if i + len > n {
                    continue;
                }
                let c = cost(&out) + dp[i + len];
                if c < best {
                    best = c;
                    best_choice = Some((pi, len, out));
                }
            }
        }
        dp[i] = best;
        choice[i] = best_choice;
    }
    let mut edits: Vec<(usize, usize, Vec<Op>)> = vec![];
    let mut i = 0;
    while i < n {
        match &choice[i] {
            Some((_, len, out)) => {
                edits.push((i, *len, out.clone()));
                i += len;
            }
            None => i += 1,
        }
    }
    if edits.is_empty() {
        None
    } else {
        Some(edits)
    }
}

pub struct PeepholePass;

impl Pass for PeepholePass {
    fn name(&self) -> &'static str {
        "peephole_dp"
    }
    fn run(&self, p: &mut Program, ctx: &mut PassCtx) {
        if p.ins.is_empty() {
            return;
        }
        let out_live = if ctx.out_live.is_empty() {
            crate::opt::default_out_live(p)
        } else {
            ctx.out_live.clone()
        };
        let (live_in, _) = crate::opt::liveness(p, &out_live);
        let edits = match dp_rewrite(p, &out_live, &live_in, ctx.lanes) {
            Some(e) => e,
            None => return,
        };
        let mut removed = vec![false; p.ins.len()];
        let mut out: Vec<Op> = vec![];
        // position in the output stream of each old instruction index
        let mut newpos = vec![0usize; p.ins.len() + 1];
        let mut i = 0;
        let mut k = 0;
        while i < p.ins.len() {
            newpos[i] = k;
            let e = edits.iter().find(|(s, _, _)| *s == i);
            match e {
                Some((_, len, repl)) => {
                    for d in 0..*len {
                        removed[i + d] = true;
                    }
                    for r in repl {
                        out.push(r.clone());
                    }
                    k += repl.len();
                    i += len;
                }
                None => {
                    out.push(p.ins[i].clone());
                    k += 1;
                    i += 1;
                }
            }
        }
        newpos[p.ins.len()] = k;
        let old_len = p.ins.len();
        p.ins = out;
        let fix = |t: usize| newpos[t.min(old_len)];
        for op in &mut p.ins {
            match op {
                Op::Jmp(t) => *t = fix(*t),
                Op::Jz(_, t)
                | Op::Jnz(_, t)
                | Op::JPin(_, t)
                | Op::JnPin(_, t)
                | Op::Jgtv { t, .. }
                | Op::Jltv { t, .. } => {
                    *t = fix(*t);
                }
                _ => {}
            }
        }
        p.bundles.clear();
        if ctx.verbose {
            let after = p.ins.len();
            let rewrites = edits.len();
            let removed = old_len.saturating_sub(after);
            ctx.verbose_event(
                "peephole_dp",
                ctx.step,
                &format!(
                    "dynamic-programming peephole rewrites: {} match{} applied",
                    rewrites,
                    if rewrites == 1 { "" } else { "es" }
                ),
                vec![
                    VerboseMetric {
                        label: "instructions before".into(),
                        value: old_len.to_string(),
                        highlight: false,
                    },
                    VerboseMetric {
                        label: "instructions after".into(),
                        value: after.to_string(),
                        highlight: removed > 0,
                    },
                    VerboseMetric {
                        label: "rewrites applied".into(),
                        value: rewrites.to_string(),
                        highlight: rewrites > 0,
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
