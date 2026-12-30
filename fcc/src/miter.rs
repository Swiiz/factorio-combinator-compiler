//! Bounded-equivalence miter for two machines: encode both transition
//! relations over `W`-bit value vectors and check that, starting from equal
//! states with equal input schedules, the observable outputs agree for `k`
//! ticks. UNSAT = equivalent (verified by `varisat`).

use crate::bitvec::BitVec;
use crate::ir::{Atom, BOpKind, Machine, Op, Program};
use crate::sat::{solve, Cnf, SatResult};
use std::collections::HashMap;

pub struct MiterResult {
    pub equivalent: bool,
    pub ticks: usize,
    pub trace: Option<Vec<(usize, String)>>,
}

/// Encode one machine tick: state (p,q pc) -> (p', q', pc').
struct TickEnc<'a> {
    m: &'a Machine,
    p: Vec<BitVec>,
    q: Vec<BitVec>,
}

fn onehot(cnf: &mut Cnf, state: &[i32], k: usize) -> i32 {
    // returns the literal selecting bundle k (or false when not active)
    if k >= state.len() {
        cnf.gate(false)
    } else {
        state[k]
    }
}

fn guard_ok(
    cnf: &mut Cnf,
    enc: &TickEnc,
    g: &[Atom],
    pins: &HashMap<String, i64>,
    pin_lits: &HashMap<String, i32>,
) -> i32 {
    let mut acc = cnf.gate(true);
    for a in g {
        let t = match a {
            Atom::Var { x, z } => {
                let idx = enc
                    .m
                    .order
                    .iter()
                    .position(|v| v == x)
                    .unwrap_or(enc.m.order.len());
                let pv = if idx < enc.p.len() {
                    enc.p[idx].clone()
                } else {
                    BitVec::constant(cnf, 0, 16)
                };
                let qv = if idx < enc.q.len() {
                    enc.q[idx].clone()
                } else {
                    BitVec::constant(cnf, 0, 16)
                };
                if *z {
                    BitVec::le(cnf, &pv, &qv)
                } else {
                    BitVec::gt(cnf, &pv, &qv)
                }
            }
            Atom::Pin { pin, hi } => {
                let l = pin_lits
                    .get(pin)
                    .copied()
                    .unwrap_or_else(|| cnf.gate(false));
                if *hi {
                    l
                } else {
                    cnf.not(l)
                }
            }
            Atom::Cmp { gt, hi, x, p } => {
                // pin vs register (or port): modelled with the pin value
                let pv = pins.get(p).copied().unwrap_or(0);
                let rv = pins.get(x).copied().unwrap_or(0);
                let xk = BitVec::constant(cnf, pv, 16);
                let yk = BitVec::constant(cnf, rv, 16);
                if *gt {
                    if *hi {
                        BitVec::gt(cnf, &xk, &yk)
                    } else {
                        BitVec::le(cnf, &xk, &yk)
                    }
                } else if *hi {
                    BitVec::lt(cnf, &xk, &yk)
                } else {
                    BitVec::ge(cnf, &xk, &yk)
                }
            }
        };
        acc = cnf.and(acc, t);
    }
    acc
}

/// Encode and compare two machines for `ticks` steps.
pub fn miter_equiv(
    m1: &Machine,
    m2: &Machine,
    ticks: usize,
    pins: &HashMap<String, i64>,
) -> MiterResult {
    let mut cnf = Cnf::new();
    let w = 16usize;
    let vars: Vec<String> = {
        let mut v: Vec<String> = m1.order.clone();
        for x in &m2.order {
            if !v.contains(x) {
                v.push(x.clone());
            }
        }
        v
    };
    // pin schedules are identical: pin literals (value > 0)
    let pin_lits: HashMap<String, i32> = {
        let mut m = HashMap::new();
        for k in pins.keys() {
            let v = pins.get(k).copied().unwrap_or(0);
            let l = cnf.gate(v > 0);
            m.insert(k.clone(), l);
        }
        m
    };
    // initial states
    let mut p1: Vec<BitVec> = vars
        .iter()
        .map(|_| BitVec::constant(&mut cnf, 0, w))
        .collect();
    let mut q1: Vec<BitVec> = vars
        .iter()
        .map(|_| BitVec::constant(&mut cnf, 0, w))
        .collect();
    let mut p2 = p1.clone();
    let mut q2 = q1.clone();
    // constant registers start at their baked value
    for (name, v) in &m1.cregs {
        if let Some(i) = vars.iter().position(|x| x == name) {
            p1[i] = BitVec::constant(&mut cnf, *v, w);
        }
    }
    for (name, v) in &m2.cregs {
        if let Some(i) = vars.iter().position(|x| x == name) {
            p2[i] = BitVec::constant(&mut cnf, *v, w);
        }
    }
    let mut pc1 = vec![cnf.gate(false); m1.bundles.len()];
    if !pc1.is_empty() {
        pc1[0] = cnf.gate(true);
    }
    let mut pc2 = vec![cnf.gate(false); m2.bundles.len()];
    if !pc2.is_empty() {
        pc2[0] = cnf.gate(true);
    }
    let mut obs_all = cnf.gate(true);
    let mut first_tick = true;
    // tick k: apply both machines
    for _tick in 0..ticks {
        // machine 1
        let e1 = step_encode(
            m1,
            &mut cnf,
            TickState {
                p: p1,
                q: q1,
                pc: pc1,
            },
            &pin_lits,
            pins,
            w,
        );
        p1 = e1.p;
        q1 = e1.q;
        pc1 = e1.pc;
        let e2 = step_encode(
            m2,
            &mut cnf,
            TickState {
                p: p2,
                q: q2,
                pc: pc2,
            },
            &pin_lits,
            pins,
            w,
        );
        p2 = e2.p;
        q2 = e2.q;
        pc2 = e2.pc;
        // observable equality: output variables (and all shared variables)
        let mut diffs = vec![];
        for (i, v) in vars.iter().enumerate() {
            let obs = m1.ports.outs.iter().any(|o| o.v == *v) || vars.len() <= 8;
            if obs {
                let a = BitVec::eq(&mut cnf, &p1[i], &p2[i]);
                let b = BitVec::eq(&mut cnf, &q1[i], &q2[i]);
                diffs.push(cnf.and(a, b));
            }
        }
        let all = diffs.iter().fold(cnf.gate(true), |acc, &d| cnf.and(acc, d));
        if first_tick {
            obs_all = all;
            first_tick = false;
        } else {
            obs_all = cnf.and(obs_all, all);
        }
    }
    // final check: a divergence exists iff the gates can falsify the conjunction
    let nd = cnf.not(obs_all);
    let res = solve(&cnf, &[nd]);
    let equivalent = matches!(res, SatResult::Unsat);
    MiterResult {
        equivalent,
        ticks,
        trace: None,
    }
}

/// One tick's worth of machine state: data values and the program counter.
struct TickState {
    p: Vec<BitVec>,
    q: Vec<BitVec>,
    pc: Vec<i32>,
}

fn step_encode(
    m: &Machine,
    cnf: &mut Cnf,
    st: TickState,
    pin_lits: &HashMap<String, i32>,
    pins: &HashMap<String, i64>,
    w: usize,
) -> TickState {
    let TickState { p, q, pc } = st;
    let enc = TickEnc {
        m,
        p: p.clone(),
        q: q.clone(),
    };
    let mut np = p.clone();
    let mut nq = q.clone();
    let mut npc = vec![cnf.gate(false); pc.len()];
    for (k, bu) in m.bundles.iter().enumerate() {
        // bundle k active?
        let act = onehot(cnf, &pc, k);
        for o in &bu.ops {
            let g = guard_ok(cnf, &enc, &o.g, pins, pin_lits);
            let cond = cnf.and(act, g);
            let idx = m.order.iter().position(|v| v == &o.x);
            let idx = match idx {
                Some(i) => i,
                None => continue,
            };
            match &o.k {
                BOpKind::P { step, .. }
                | BOpKind::T {
                    step: Some(step), ..
                } => {
                    let added = BitVec::add_const(cnf, &p[idx], *step);
                    np[idx] = BitVec::mux(cnf, cond, &added, &np[idx]);
                }
                BOpKind::T { set: Some(set), .. } => {
                    let cur = BitVec::gt(cnf, &p[idx], &q[idx]);
                    let g = cnf.gate(*set);
                    let flips = cnf.xor(cur, g);
                    let old = np[idx].clone();
                    if *set {
                        let one = BitVec::constant(cnf, 1, w);
                        let fg = cnf.and(cond, flips);
                        np[idx] = BitVec::mux(cnf, fg, &one, &old);
                    } else {
                        let fg = cnf.and(cond, flips);
                        np[idx] = BitVec::mux(cnf, fg, &q[idx], &old);
                    }
                }
                BOpKind::T { set: None, .. } | BOpKind::Q => {
                    let pv = p[idx].clone();
                    let qv = q[idx].clone();
                    let gt = BitVec::gt(cnf, &pv, &qv);
                    let dec = cnf.and(cond, gt);
                    let one = BitVec::constant(cnf, 1, w);
                    let added = BitVec::add(cnf, &nq[idx], &one);
                    nq[idx] = BitVec::mux(cnf, dec, &added, &nq[idx]);
                }
            }
        }
        // arms: first matching wins
        let mut taken = vec![];
        for a in &bu.arms {
            let g = guard_ok(cnf, &enc, &a.g, pins, pin_lits);
            let mut earlier_free = cnf.gate(true);
            for tt in &taken {
                let n = cnf.not(*tt);
                earlier_free = cnf.and(earlier_free, n);
            }
            let a1 = cnf.and(act, g);
            let t = cnf.and(a1, earlier_free);
            taken.push(t);
            if a.t >= 0 {
                let tk = a.t as usize;
                let sel = onehot(cnf, &npc, tk);
                npc[tk] = cnf.or(sel, t);
            }
        }
    }
    TickState {
        p: np,
        q: nq,
        pc: npc,
    }
}

/// Bounded equivalence of two *programs* (not machines): encode the assembly
/// IR of both and compare the final variable values after N steps.
pub fn program_equiv(
    p1: &Program,
    p2: &Program,
    steps: usize,
    pins: &HashMap<String, i64>,
) -> bool {
    let mut cnf = Cnf::new();
    let w = 16usize;
    let vars: Vec<String> = {
        let mut v: Vec<String> = p1.order.clone();
        for x in &p2.order {
            if !v.contains(x) {
                v.push(x.clone());
            }
        }
        v
    };
    let pin_lits: HashMap<String, i32> = {
        let mut m = HashMap::new();
        for k in pins.keys() {
            let v = pins.get(k).copied().unwrap_or(0);
            m.insert(k.clone(), cnf.gate(v > 0));
        }
        m
    };
    let mut pa: Vec<BitVec> = vars
        .iter()
        .map(|_| BitVec::constant(&mut cnf, 0, w))
        .collect();
    let mut qa: Vec<BitVec> = vars
        .iter()
        .map(|_| BitVec::constant(&mut cnf, 0, w))
        .collect();
    let mut pb = pa.clone();
    let mut qb = qa.clone();
    for (name, v) in &p1.cregs {
        if let Some(i) = vars.iter().position(|x| x == name) {
            pa[i] = BitVec::constant(&mut cnf, *v, w);
        }
    }
    for (name, v) in &p2.cregs {
        if let Some(i) = vars.iter().position(|x| x == name) {
            pb[i] = BitVec::constant(&mut cnf, *v, w);
        }
    }
    for _ in 0..steps {
        let ea = step_prog(&mut cnf, p1, pa.clone(), qa.clone(), &vars, &pin_lits, w);
        pa = ea.0;
        qa = ea.1;
        let eb = step_prog(&mut cnf, p2, pb.clone(), qb.clone(), &vars, &pin_lits, w);
        pb = eb.0;
        qb = eb.1;
    }
    let mut diffs = vec![];
    for i in 0..vars.len() {
        let a = BitVec::eq(&mut cnf, &pa[i], &pb[i]);
        let b = BitVec::eq(&mut cnf, &qa[i], &qb[i]);
        diffs.push(cnf.and(a, b));
    }
    let all = diffs.iter().fold(cnf.gate(true), |acc, &d| cnf.and(acc, d));
    let nd = cnf.not(all);
    matches!(solve(&cnf, &[nd]), SatResult::Unsat)
}

fn step_prog(
    cnf: &mut Cnf,
    prog: &Program,
    p: Vec<BitVec>,
    q: Vec<BitVec>,
    vars: &[String],
    pin_lits: &HashMap<String, i32>,
    w: usize,
) -> (Vec<BitVec>, Vec<BitVec>) {
    let idx = |v: &str| vars.iter().position(|x| x == v);
    let pin_gt = |cnf: &mut Cnf, k: &str| -> i32 {
        pin_lits.get(k).copied().unwrap_or_else(|| cnf.gate(false))
    };
    let is_port = |n: &str| prog.ports.ins.iter().any(|(a, _)| a == n);
    let mut np = p.clone();
    let mut nq = q.clone();
    for op in &prog.ins {
        match op {
            Op::Inc(x) | Op::Add(x, _) => {
                if let Some(i) = idx(x) {
                    let k = match op {
                        Op::Add(_, k) => *k,
                        _ => 1,
                    };
                    let added = BitVec::add_const(cnf, &np[i], k);
                    np[i] = added;
                }
            }
            Op::Dec(x) => {
                if let Some(i) = idx(x) {
                    let dec = BitVec::gt(cnf, &p[i], &q[i]);
                    let one = BitVec::constant(cnf, 1, w);
                    let added = BitVec::add(cnf, &nq[i], &one);
                    nq[i] = BitVec::mux(cnf, dec, &added, &nq[i]);
                }
            }
            Op::Jz(..)
            | Op::Jnz(..)
            | Op::Jmp(_)
            | Op::JPin(..)
            | Op::JnPin(..)
            | Op::Jgtv { .. }
            | Op::Jltv { .. }
            | Op::Halt
            | Op::Nop => {}
            Op::Tick(rules) => {
                let _ = (pin_gt, is_port);
                // synchronous tick rules: modelled like the machine
                for r in rules {
                    if r.rom.is_some() {
                        continue;
                    }
                    if let Some(i) = idx(&r.x) {
                        if let Some(a) = r.add {
                            let added = BitVec::add_const(cnf, &np[i], a);
                            np[i] = added;
                        } else {
                            let cur = BitVec::gt(cnf, &np[i], &nq[i]);
                            let g = cnf.gate(r.set);
                            let flips = cnf.xor(cur, g);
                            let old = np[i].clone();
                            if r.set {
                                let one = BitVec::constant(cnf, 1, w);
                                np[i] = BitVec::mux(cnf, flips, &one, &old);
                            } else {
                                np[i] = BitVec::mux(cnf, flips, &nq[i], &old);
                            }
                        }
                    }
                }
            }
        }
    }
    (np, nq)
}
