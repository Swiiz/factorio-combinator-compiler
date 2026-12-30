//! Simulator: the fast interpreter (`fr_slice`, the same semantics as the
//! backend), the exact combinator-network evaluator (`eval_c`/`step`), and
//! bisimulation minimisation (`minimize`) used for loop periods.

use crate::ir::*;
use std::collections::{BTreeMap, HashMap};

// ------------------------------------------------------- fast interpreter ---

pub struct Fr {
    pub p: HashMap<String, i64>,
    pub q: HashMap<String, i64>,
    pub pc: i64,
    pub c: u64,
    pub max: u64,
    pub cregs: BTreeMap<String, i64>,
    pub pins: HashMap<String, i64>,
    pub halted_seen: bool,
}

impl Fr {
    pub fn var(&self, v: &str) -> i64 {
        self.p.get(v).copied().unwrap_or(0) - self.q.get(v).copied().unwrap_or(0)
    }
    /// All variable values at once, in the machine's variable order.
    pub fn var_all(&self, order: &[String]) -> Vec<i64> {
        order.iter().map(|v| self.var(v)).collect()
    }
    fn rv(&self, m: &Machine, x: &str) -> i64 {
        if m.pins.contains_key(x) {
            self.pins.get(x).copied().unwrap_or(0)
        } else {
            self.var(x)
        }
    }
    fn ok(&self, m: &Machine, g: &[Atom]) -> bool {
        g.iter().all(|a| match a {
            Atom::Var { x, z } => {
                (self.p.get(x).copied().unwrap_or(0) > self.q.get(x).copied().unwrap_or(0)) != *z
            }
            Atom::Pin { pin, hi } => (self.pins.get(pin).copied().unwrap_or(0) > 0) == *hi,
            Atom::Cmp { gt, hi, x, p } => {
                (if *gt {
                    self.pins.get(p).copied().unwrap_or(0) > self.rv(m, x)
                } else {
                    self.pins.get(p).copied().unwrap_or(0) < self.rv(m, x)
                }) == *hi
            }
        })
    }
    fn lit_ok(&self, l: &Lit) -> bool {
        let v = if let Some(pin) = &l.pin {
            self.pins.get(pin).copied().unwrap_or(0)
        } else {
            self.var(l.x.as_deref().unwrap_or(""))
        };
        (v > l.k) != l.neg
    }
}

pub fn fr_init(m: &Machine, pins: HashMap<String, i64>, max: u64) -> Fr {
    let mut p = HashMap::new();
    let mut q = HashMap::new();
    for v in &m.order {
        p.insert(v.clone(), 0);
        q.insert(v.clone(), 0);
    }
    for (v, k) in &m.cregs {
        p.insert(v.clone(), *k);
        q.insert(v.clone(), 0);
    }
    Fr {
        p,
        q,
        pc: 0,
        c: 0,
        max,
        cregs: m.cregs.clone(),
        pins,
        halted_seen: false,
    }
}

/// Run up to `lim` ticks (or halt / the step cap).
pub fn fr_slice(f: &mut Fr, m: &Machine, lim: u64) {
    let lim = lim.min(f.max);
    while f.pc >= 0 && f.c < lim {
        let b = &m.bundles[f.pc as usize];
        f.c += 1;
        // working ops
        let mut w: Vec<&BOp> = b
            .ops
            .iter()
            .filter(|o| match &o.k {
                BOpKind::P { .. } | BOpKind::Q => f.ok(m, &o.g),
                BOpKind::T { set, step } => {
                    f.ok(m, &o.g)
                        && (step.is_some()
                            || (f.p.get(&o.x).copied().unwrap_or(0)
                                > f.q.get(&o.x).copied().unwrap_or(0))
                                != set.unwrap_or(false))
                        && o.lits.iter().all(|l| f.lit_ok(l))
                }
            })
            .collect();
        if w.len() > 1 {
            if let BOpKind::T { .. } = w[0].k {
                // one action per signal per tick, however many rules match
                let mut seen: BTreeMap<String, usize> = BTreeMap::new();
                let mut keep: Vec<&BOp> = vec![];
                for o in w.drain(..) {
                    let key = match &o.k {
                        BOpKind::T { set, step } => {
                            let tag = if let Some(s) = step {
                                format!("a{}", s)
                            } else if set == &Some(true) {
                                "+".into()
                            } else {
                                "-".into()
                            };
                            format!("{}{}", o.x, tag)
                        }
                        _ => o.x.clone(),
                    };
                    if seen.insert(key.clone(), 0).is_none() {
                        keep.push(o);
                    }
                }
                w = keep;
            }
        }
        let arm = b.arms.iter().find(|a| f.ok(m, &a.g));
        for o in &w {
            match &o.k {
                BOpKind::P { step, .. } => {
                    *f.p.entry(o.x.clone()).or_insert(0) += step;
                }
                BOpKind::T { set, step } => {
                    if let Some(s) = step {
                        *f.p.entry(o.x.clone()).or_insert(0) += s;
                    } else if set == &Some(true) {
                        *f.p.entry(o.x.clone()).or_insert(0) += 1;
                    } else {
                        *f.q.entry(o.x.clone()).or_insert(0) += 1;
                    }
                }
                BOpKind::Q => {
                    let p = f.p.get(&o.x).copied().unwrap_or(0);
                    let q = f.q.get(&o.x).copied().unwrap_or(0);
                    if p > q {
                        *f.q.entry(o.x.clone()).or_insert(0) += 1;
                    }
                }
            }
        }
        f.pc = match arm {
            Some(a) => a.t as i64,
            None => -1,
        };
        if f.pc < 0 {
            f.halted_seen = true;
        }
    }
}

pub struct RunResult {
    pub steps: u64,
    pub period: Option<u64>,
    pub halted: bool,
    pub p: HashMap<String, i64>,
    pub q: HashMap<String, i64>,
    pub pc: i64,
}

pub fn fast_run(m: &Machine, pins: HashMap<String, i64>, max: u64) -> RunResult {
    let mut f = fr_init(m, pins, max);
    let mx = f.max;
    fr_slice(&mut f, m, mx);
    RunResult {
        steps: f.c,
        period: None,
        halted: f.pc < 0,
        p: f.p,
        q: f.q,
        pc: f.pc,
    }
}

/// Exact loop period by repeated-state detection (deterministic machine).
pub fn period_exact(m: &Machine, pins: HashMap<String, i64>, max: u64) -> Option<u64> {
    let mut seen: HashMap<(i64, Vec<(String, i64)>), u64> = HashMap::new();
    let mut f = fr_init(m, pins, max);
    while f.pc >= 0 && f.c < max {
        let key = (
            f.pc,
            m.order
                .iter()
                .map(|v| (v.clone(), f.var(v)))
                .collect::<Vec<_>>(),
        );
        if let Some(at) = seen.get(&key) {
            return Some(f.c - at);
        }
        seen.insert(key, f.c);
        let step = f.c + 1;
        fr_slice(&mut f, m, step);
    }
    None
}

/// A straightforward one-instruction-per-step interpreter of the assembly IR:
/// the reference semantics against which the compiled machine is checked.
pub fn interpret(prog: &Program, pins: &HashMap<String, i64>, max_steps: u64) -> RunResult {
    let mut p: HashMap<String, i64> = HashMap::new();
    let mut q: HashMap<String, i64> = HashMap::new();
    for v in &prog.order {
        p.insert(v.clone(), 0);
        q.insert(v.clone(), 0);
    }
    for (v, k) in &prog.cregs {
        p.insert(v.clone(), *k);
        q.insert(v.clone(), 0);
    }
    let is_port = |n: &str| prog.ports.ins.iter().any(|(a, _)| a == n);
    let rv = |p: &HashMap<String, i64>, q: &HashMap<String, i64>, x: &str| -> i64 {
        if is_port(x) {
            pins.get(x).copied().unwrap_or(0)
        } else {
            p.get(x).copied().unwrap_or(0) - q.get(x).copied().unwrap_or(0)
        }
    };
    let mut pc = 0usize;
    let n = prog.ins.len();
    let mut c = 0u64;
    while pc < n && c < max_steps {
        c += 1;
        match &prog.ins[pc] {
            Op::Nop => pc += 1,
            Op::Inc(x) => {
                *p.entry(x.clone()).or_insert(0) += 1;
                pc += 1;
            }
            Op::Add(x, k) => {
                *p.entry(x.clone()).or_insert(0) += k;
                pc += 1;
            }
            Op::Dec(x) => {
                let pv = p.get(x).copied().unwrap_or(0);
                let qv = q.get(x).copied().unwrap_or(0);
                if pv > qv {
                    *q.entry(x.clone()).or_insert(0) += 1;
                }
                pc += 1;
            }
            Op::Jmp(t) => pc = *t,
            Op::Jz(x, t) => {
                pc = if p.get(x).copied().unwrap_or(0) - q.get(x).copied().unwrap_or(0) == 0 {
                    *t
                } else {
                    pc + 1
                }
            }
            Op::Jnz(x, t) => {
                pc = if p.get(x).copied().unwrap_or(0) - q.get(x).copied().unwrap_or(0) != 0 {
                    *t
                } else {
                    pc + 1
                }
            }
            Op::JPin(pin, t) => {
                pc = if pins.get(pin).copied().unwrap_or(0) > 0 {
                    *t
                } else {
                    pc + 1
                }
            }
            Op::JnPin(pin, t) => {
                pc = if pins.get(pin).copied().unwrap_or(0) > 0 {
                    pc + 1
                } else {
                    *t
                }
            }
            Op::Jgtv { x, t, p: port } => {
                pc = if pins.get(port).copied().unwrap_or(0) > rv(&p, &q, x) {
                    *t
                } else {
                    pc + 1
                }
            }
            Op::Jltv { x, t, p: port } => {
                pc = if pins.get(port).copied().unwrap_or(0) < rv(&p, &q, x) {
                    *t
                } else {
                    pc + 1
                }
            }
            Op::Halt => {
                return RunResult {
                    steps: c,
                    period: None,
                    halted: true,
                    p,
                    q,
                    pc: -1,
                }
            }
            Op::Tick(rules) => {
                // synchronous: read all, then write
                let mut writes: Vec<(&TickRule, i64)> = vec![];
                for r in rules {
                    if r.rom.is_some() {
                        continue;
                    }
                    let val = |lv: &Lit| -> i64 {
                        if let Some(pin) = &lv.pin {
                            pins.get(pin).copied().unwrap_or(0)
                        } else {
                            p.get(lv.x.as_deref().unwrap_or("")).copied().unwrap_or(0)
                                - q.get(lv.x.as_deref().unwrap_or("")).copied().unwrap_or(0)
                        }
                    };
                    let on = r.lits.iter().all(|l| (val(l) > l.k) != l.neg);
                    if !on {
                        continue;
                    }
                    if r.rom.is_some() {
                        continue;
                    }
                    let cur = p.get(&r.x).copied().unwrap_or(0) - q.get(&r.x).copied().unwrap_or(0);
                    if let Some(a) = r.add {
                        if a != 0 {
                            writes.push((r, a));
                        }
                    } else if (cur > 0) != r.set {
                        writes.push((r, if r.set { 1 } else { 0 }));
                    }
                }
                // one action per signal per tick, however many rules match
                {
                    let mut seen: BTreeMap<String, (&TickRule, i64)> = BTreeMap::new();
                    for (r, v) in writes {
                        let tag = if r.add.is_some() {
                            format!("a{}", v)
                        } else if v == 1 {
                            "+".into()
                        } else {
                            "-".into()
                        };
                        seen.entry(format!("{}{}", r.x, tag)).or_insert((r, v));
                    }
                    for (r, v) in seen.into_values() {
                        if r.add.is_some() {
                            *p.entry(r.x.clone()).or_insert(0) += v;
                        } else if v == 1 {
                            *p.entry(r.x.clone()).or_insert(0) += 1;
                        } else {
                            *q.entry(r.x.clone()).or_insert(0) += 1;
                        }
                    }
                }
                pc += 1;
            }
        }
    }
    RunResult {
        steps: c,
        period: None,
        halted: false,
        p,
        q,
        pc: pc as i64,
    }
}

// ------------------------------------------------- exact network evaluator --

#[derive(Clone, Default)]
pub struct Wire {
    pub m: HashMap<String, i64>,
    pub f: HashMap<String, i64>,
    pub s: HashMap<String, i64>,
}

impl Wire {
    pub fn fresh(m: &Machine) -> Wire {
        let mut w = Wire::default();
        for (sig, v) in &m.dict {
            w.f.insert(sig.key(), *v);
        }
        w
    }
    pub fn val(&self, net: Net, s: &str) -> i64 {
        let map = match net {
            Net::Red => &self.m,
            Net::Green => &self.f,
            Net::Rom => &self.s,
        };
        map.get(s).copied().unwrap_or(0)
    }
    pub fn var(&self, m: &Machine, v: &str) -> i64 {
        let px = m.px.get(v).map(|s| s.key()).unwrap_or_default();
        let qx = m.qx.get(v).map(|s| s.key()).unwrap_or_default();
        (self.m.get(&px).copied().unwrap_or(0) + self.s.get(&px).copied().unwrap_or(0)
            - self.m.get(&qx).copied().unwrap_or(0))
            / m.weight.get(v).copied().unwrap_or(1)
    }
}

fn cmpv(a: i64, op: CmpOp, b: i64) -> bool {
    match op {
        CmpOp::Eq => a == b,
        CmpOp::Ne => a != b,
        CmpOp::Lt => a < b,
        CmpOp::Gt => a > b,
        CmpOp::Le => a <= b,
        CmpOp::Ge => a >= b,
    }
}

/// Evaluate one combinator: outputs as (signal key, value) pairs.
///
/// The conditions are OR-groups of ANDs; a group is evaluated left to right
/// with early exit, so a candidate typically tests one or two conditions.
pub fn eval_c(c: &Comb, st: &Wire) -> Vec<(String, i64)> {
    let lv = |x: &Operand, e: &str| -> i64 {
        match x {
            Operand::Const(k) => *k,
            Operand::Sig(sig, net) => {
                if sig.name == "signal-each" {
                    st.val(*net, e)
                } else {
                    st.val(*net, &sig.key())
                }
            }
        }
    };
    let rv = |x: &Operand, e: &str| lv(x, e);
    let rw = |r: &Row, e: &str| -> i64 {
        if r.copy {
            st.val(r.net.unwrap_or(Net::Red), e)
        } else {
            r.k
        }
    };
    // candidate signals on the input wires
    let mut cand: Vec<String> = vec![];
    if c.in_red {
        for k in st.m.keys() {
            cand.push(k.clone());
        }
    }
    if c.in_green {
        for k in st.f.keys() {
            cand.push(k.clone());
        }
    }
    cand.sort();
    cand.dedup();
    let mut o = vec![];
    // Split the conditions into OR-groups once so each candidate can bail out
    // of a group as soon as one of its conditions fails.
    let groups: Vec<&[Cond]> = {
        let mut gs: Vec<&[Cond]> = vec![];
        let mut start = 0usize;
        for (i, q) in c.conds.iter().enumerate() {
            if q.or && i > start {
                gs.push(&c.conds[start..i]);
                start = i;
            }
        }
        if start < c.conds.len() {
            gs.push(&c.conds[start..]);
        }
        gs
    };
    let ev = |e: &str| -> bool {
        for g in &groups {
            if g.iter()
                .all(|q| cmpv(lv(&q.left, e), q.op, rv(&q.right, e)))
            {
                return true;
            }
        }
        false
    };
    if c.rom {
        if ev("") {
            for r in &c.rows {
                o.push((r.sig.key(), r.k));
            }
        }
        return o;
    }
    for e in cand {
        if ev(&e) {
            for r in &c.rows {
                o.push((e.clone(), rw(r, &e)));
            }
        } else {
            for r in &c.else_rows {
                o.push((e.clone(), rw(r, &e)));
            }
        }
    }
    o
}

/// One machine tick of the exact combinator network.
pub fn step(m: &Machine, st: &mut Wire, pins: &HashMap<String, i64>) {
    let mut nn = Wire::default();
    for (sig, v) in &m.dict {
        nn.f.insert(sig.key(), *v);
    }
    for (k, sig) in &m.pins {
        let v = pins.get(k).copied().unwrap_or(0);
        if v > 0 {
            *nn.f.entry(sig.key()).or_insert(0) += v;
        }
    }
    for c in &m.combs {
        for (s, v) in eval_c(c, st) {
            let out = match c.out {
                Net::Red => &mut nn.m,
                Net::Green => &mut nn.f,
                Net::Rom => &mut nn.s,
            };
            *out.entry(s).or_insert(0) += v;
        }
    }
    for map in [&mut nn.m, &mut nn.f, &mut nn.s] {
        map.retain(|_, v| *v != 0);
    }
    *st = nn;
}

/// The currently active bundles (PC signals with odd values).
/// The machine-state value of a variable (red data wire only, no ROM output).
pub fn state_var(m: &Machine, st: &Wire, v: &str) -> i64 {
    let px = m.px.get(v).map(|s| s.key()).unwrap_or_default();
    let qx = m.qx.get(v).map(|s| s.key()).unwrap_or_default();
    (st.m.get(&px).copied().unwrap_or(0) - st.m.get(&qx).copied().unwrap_or(0))
        / m.weight.get(v).copied().unwrap_or(1)
}

/// All machine-state values at once (for fast comparison loops).
pub fn state_all(m: &Machine, st: &Wire) -> Vec<i64> {
    m.order.iter().map(|v| state_var(m, st, v)).collect()
}

pub fn active(m: &Machine, st: &Wire) -> Vec<usize> {
    m.p.iter()
        .enumerate()
        .filter(|(k, sig)| {
            st.f.get(&sig.key()).copied().unwrap_or(0) == ID_BASE + 2 * (*k as i64) + 3
        })
        .map(|(k, _)| k)
        .collect()
}

// ----------------------------------------------------- bisimulation reduction --

pub struct Minimized {
    /// class representative per explored state
    pub classes: Vec<usize>,
    /// (from class, to class)
    pub trans: Vec<(usize, usize)>,
    pub period: Option<usize>,
    pub n_states: usize,
    pub initial: usize,
}

/// Explore the exact (pc, var-values) transition system, then Moore-style
/// partition refinement. The period is the cycle length through the initial
/// state's equivalence class.
pub fn minimize(m: &Machine, pins: HashMap<String, i64>, max_states: usize) -> Minimized {
    let mut idx: HashMap<(i64, Vec<i64>), usize> = HashMap::new();
    let mut states: Vec<(i64, Vec<i64>)> = vec![];
    let mut next: Vec<usize> = vec![];
    let mut f = fr_init(m, pins, 1_000_000);
    let mut pred: Option<usize> = None;
    loop {
        if states.len() >= max_states {
            break;
        }
        let key = (
            f.pc,
            m.order
                .iter()
                .map(|v| f.p.get(v).copied().unwrap_or(0) - f.q.get(v).copied().unwrap_or(0))
                .collect::<Vec<_>>(),
        );
        if let Some(&pos) = idx.get(&key) {
            if let Some(p) = pred {
                let old = next[p];
                let _ = old;
                next[p] = pos;
            }
            break;
        }
        let i = states.len();
        if let Some(p) = pred {
            next[p] = i;
        }
        idx.insert(key.clone(), i);
        states.push(key);
        next.push(i);
        if f.pc < 0 {
            break;
        }
        pred = Some(i);
        let step = f.c + 1;
        fr_slice(&mut f, m, step);
    }
    let n = states.len().max(1);
    let halting = states.iter().any(|s| s.0 < 0);
    // Moore partition refinement: split by (output vector) then by successor class
    let out_vars: Vec<String> = {
        let mut s: Vec<String> = vec![];
        for o in &m.ports.outs {
            s.push(o.v.clone());
        }
        for sc in &m.ports.screens {
            for y in 0..sc.h {
                for x in 0..sc.w {
                    s.push(format!("{}_{}_{}", sc.name, x, y));
                }
            }
        }
        for (nm, nn) in &m.ports.disp {
            for i in 0..*nn {
                for k in 0..10 {
                    s.push(format!("{}_d{}_{}", nm, i, k));
                }
            }
        }
        if s.is_empty() {
            m.order.clone()
        } else {
            s
        }
    };
    let out_ix: Vec<usize> = out_vars
        .iter()
        .filter_map(|v| m.order.iter().position(|o| o == v))
        .collect();
    let mut cls: Vec<usize> = vec![0; n];
    // initial partition by output vector
    {
        let mut map: HashMap<Vec<i64>, usize> = HashMap::new();
        for i in 0..n {
            let key: Vec<i64> = out_ix.iter().map(|j| states[i].1[*j]).collect();
            let id = map.len();
            let c = *map.entry(key).or_insert(id);
            cls[i] = c;
        }
    }
    // refine
    loop {
        let mut map: HashMap<(usize, usize), usize> = HashMap::new();
        let mut new_cls = vec![0usize; n];
        let mut changed = false;
        for i in 0..n {
            let key = (cls[i], cls[next[i]]);
            let id = map.len();
            let c = *map.entry(key).or_insert(id);
            new_cls[i] = c;
        }
        for i in 0..n {
            if new_cls[i] != cls[i] {
                changed = true;
            }
        }
        cls = new_cls;
        if !changed {
            break;
        }
    }
    let ncls = cls.iter().copied().max().map(|x| x + 1).unwrap_or(0);
    let mut mtrans: Vec<(usize, usize)> = vec![];
    for i in 0..states.len() {
        mtrans.push((cls[i], cls[next[i]]));
    }
    mtrans.sort();
    mtrans.dedup();
    // period: walk from the initial class until a class repeats
    let init = cls[0];
    let mut at = init;
    let mut dist: HashMap<usize, usize> = HashMap::new();
    let mut period = None;
    for d in 0..ncls + 1 {
        if let Some(d0) = dist.get(&at) {
            period = Some(d - d0);
            break;
        }
        dist.insert(at, d);
        at = match mtrans.iter().find(|(a, _)| *a == at) {
            Some((_, b)) => *b,
            None => break,
        };
    }
    let period = if halting { None } else { period };
    Minimized {
        classes: cls,
        trans: mtrans,
        period,
        n_states: n,
        initial: init,
    }
}
