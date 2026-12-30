//! Backend: bundles + signal assignment -> the combinator network.
//!
//! Faithful port of the reference `compile()`: signal packing (a variable
//! reuses the PC signal of any bundle that never touches it), the lane
//! structure (one decider per lane), the retain semantics (fast/safe), the
//! PC combinator, and the ROM deciders.

use crate::ir::*;
use crate::sigpool;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// merged retain (the first add decider also retains)
    Fast,
    /// separate retain decider
    Safe,
}

#[derive(Clone, Debug)]
pub struct CodegenOpts {
    pub lanes: u32,
    pub mode: Mode,
    pub pack: bool,
    /// quality variants widen the signal pool 5x
    pub qualities: bool,
    /// PC packing: maximum bipartite matching (true) or greedy round-robin
    pub matching: bool,
    /// Batch ROM rules by guard into shared decoder combs (optimized).
    /// When false, each ROM rule gets its own separate decoder comb.
    pub rom_runtime: bool,
}

impl Default for CodegenOpts {
    fn default() -> Self {
        CodegenOpts {
            lanes: 1,
            mode: Mode::Fast,
            pack: true,
            qualities: false,
            matching: true,
            rom_runtime: true,
        }
    }
}

/// The Factorio signal pool minus reserved signals.
pub fn signal_pool(qualities: bool, reserved: &HashSet<String>) -> Vec<Signal> {
    let quals: Vec<&str> = if qualities {
        vec!["normal", "uncommon", "rare", "epic", "legendary"]
    } else {
        vec!["normal"]
    };
    let mut sigs = vec![];
    for q in quals {
        for n in sigpool::VN {
            sigs.push(Signal {
                ty: SigType::Virtual,
                name: n.to_string(),
                quality: q.to_string(),
            });
        }
        for n in sigpool::IN {
            sigs.push(Signal {
                ty: SigType::Item,
                name: n.to_string(),
                quality: q.to_string(),
            });
        }
        if q == "normal" {
            for n in sigpool::FN {
                sigs.push(Signal {
                    ty: SigType::Fluid,
                    name: n.to_string(),
                    quality: "normal".into(),
                });
            }
        }
        for (ty, list) in [
            (SigType::Recipe, sigpool::RC),
            (SigType::Entity, sigpool::EN),
            (SigType::SpaceLocation, sigpool::SL),
            (SigType::AsteroidChunk, sigpool::AC),
        ] {
            for n in list {
                sigs.push(Signal {
                    ty: ty.clone(),
                    name: n.to_string(),
                    quality: q.to_string(),
                });
            }
        }
    }
    sigs.retain(|s| !reserved.contains(&s.key()));
    sigs
}

/// Variables that can go down (a decrement or a tick-block clear). Any other
/// variable never touches its q half, so its p signal already holds its value.
fn can_decrease(prog: &Program) -> HashSet<&str> {
    let mut v = HashSet::new();
    for x in &prog.ins {
        match x {
            Op::Dec(n) => {
                v.insert(n.as_str());
            }
            Op::Tick(rules) => v.extend(
                rules
                    .iter()
                    .filter(|r| !r.set && r.add.is_none() && r.rom.is_none())
                    .map(|r| r.x.as_str()),
            ),
            _ => {}
        }
    }
    v
}

/// Variables that must be readable as one signal, mapped to the signal value
/// of one unit: plain wire outputs, RGB screen pixels (a lamp reads exactly one
/// signal) and registers compared against input ports (a decider condition
/// compares exactly two signals). Only those that can go down, or that have a
/// scale, are listed: they are updated by their own deciders, which output
/// `+weight` or `-weight`, so no arithmetic combinator is needed.
pub fn direct_vars(prog: &Program) -> HashMap<String, i64> {
    let is_port = |n: &str| prog.ports.ins.iter().any(|(p, _)| p == n);
    let mut direct: HashMap<String, i64> = HashMap::new();
    for x in &prog.ins {
        if let Op::Jgtv { x, .. } | Op::Jltv { x, .. } = x {
            if !is_port(x) && !prog.cregs.contains_key(x) {
                direct.insert(x.clone(), 1);
            }
        }
    }
    for o in prog.ports.outs.iter().filter(|o| o.wire) {
        direct.insert(o.v.clone(), 1);
    }
    for sc in prog.ports.screens.iter().filter(|s| s.md == ScreenMd::Rgb) {
        for y in 0..sc.h {
            for x in 0..sc.w {
                direct.insert(format!("{}_{}_{}", sc.name, x, y), sc.scale.max(1));
            }
        }
    }
    let down = can_decrease(prog);
    direct.retain(|v, w| *w != 1 || down.contains(v.as_str()));
    direct
}

/// Constant registers compared against input ports, in first-seen order. Their
/// values live in the constant combinator.
pub fn const_registers(prog: &Program) -> Result<Vec<String>, String> {
    let is_port = |n: &str| prog.ports.ins.iter().any(|(p, _)| p == n);
    // An input is read from the control wire, where each internal signal also
    // carries its select id: an output must not share a signal with an input.
    for o in prog.ports.outs.iter().filter(|o| o.wire) {
        let out = parse_signal(&o.sig).key();
        if prog
            .ports
            .ins
            .iter()
            .any(|(_, s)| parse_signal(s).key() == out)
        {
            return Err(format!("{} is used by both an input and an output", o.sig));
        }
    }
    let mut regs: Vec<String> = vec![];
    for x in &prog.ins {
        if let Op::Jgtv { x, p, .. } | Op::Jltv { x, p, .. } = x {
            if !is_port(p) {
                return Err(format!("unknown port {}", p));
            }
            if prog.cregs.contains_key(x) && !regs.contains(x) {
                regs.push(x.clone());
            }
        }
    }
    Ok(regs)
}

/// Conditions of the deciders that update direct variables, one decider per
/// (lane, change in signal value).
pub type DirectRules = BTreeMap<(u32, i64), Vec<Cond>>;

/// One decider per entry of `rules`: it adds `delta` to the selected signal.
pub fn direct_combs(rules: DirectRules) -> Vec<Comb> {
    rules
        .into_iter()
        .map(|((_, delta), conds)| Comb {
            name: "direct".into(),
            in_red: true,
            in_green: true,
            out: Net::Red,
            conds,
            rows: vec![Row {
                sig: Signal::each(),
                net: None,
                copy: false,
                k: delta,
            }],
            else_rows: vec![],
            rom: false,
        })
        .collect()
}

/// Comparison of a port against a register or another port. Constant registers
/// and ports are read from the control wire, direct registers from the data
/// wire.
pub fn cmp_operand(
    x: &str,
    port: &str,
    pins: &HashMap<String, Signal>,
    xs: &HashMap<String, Signal>,
    px: &HashMap<String, Signal>,
) -> Operand {
    if let Some(s) = xs.get(x).or_else(|| pins.get(x)) {
        Operand::Sig(s.clone(), Net::Green)
    } else if let Some(s) = px.get(x) {
        Operand::Sig(s.clone(), Net::Red)
    } else {
        Operand::Sig(pins[port].clone(), Net::Green)
    }
}

// condition helpers -----------------------------------------------------------

fn cst(k: i64) -> Operand {
    Operand::Const(k)
}
fn rd(sig: Signal) -> Operand {
    Operand::Sig(sig, Net::Red)
}
fn cond(l: Operand, op: CmpOp, r: Operand) -> Cond {
    Cond {
        left: l,
        op,
        right: r,
        or: false,
    }
}
fn term(cs: Vec<Cond>) -> Vec<Cond> {
    cs.into_iter()
        .enumerate()
        .map(|(i, mut c)| {
            c.or = i == 0;
            c
        })
        .collect()
}

struct Cg {
    p: Vec<Signal>,
    px: HashMap<String, Signal>,
    qx: HashMap<String, Signal>,
    /// select ids, in insertion order (for the dict)
    idv: Vec<(Signal, i64)>,
    /// signal key -> select id
    idm: HashMap<String, i64>,
    xs: HashMap<String, Signal>,
    single: HashSet<String>,
    pins: HashMap<String, Signal>,
    /// signal key -> shared PC select id
    shared: HashMap<String, i64>,
}

impl Cg {
    fn pc(&self, k: usize) -> Cond {
        cond(
            Operand::Sig(self.p[k].clone(), Net::Green),
            CmpOp::Eq,
            cst(ID_BASE + 2 * k as i64 + 3),
        )
    }
    fn tgt(&self, t: usize) -> Vec<Cond> {
        vec![
            cond(
                Operand::Sig(Signal::each(), Net::Green),
                CmpOp::Ge,
                cst(ID_BASE + 2 * t as i64 + 2),
            ),
            cond(
                Operand::Sig(Signal::each(), Net::Green),
                CmpOp::Le,
                cst(ID_BASE + 2 * t as i64 + 3),
            ),
        ]
    }
    fn sel_id(&self, sig: &Signal) -> i64 {
        self.idm
            .get(&sig.key())
            .copied()
            .or_else(|| self.shared.get(&sig.key()).copied())
            .unwrap_or(0)
    }
    fn sel(&self, sig: &Signal) -> Cond {
        cond(
            Operand::Sig(Signal::each(), Net::Green),
            CmpOp::Eq,
            cst(self.sel_id(sig)),
        )
    }
    fn lit(&self, l: &Lit) -> Cond {
        match &l.pin {
            Some(pin) => cond(
                Operand::Sig(self.pins[pin].clone(), Net::Green),
                if l.neg { CmpOp::Le } else { CmpOp::Gt },
                cst(l.k),
            ),
            None => {
                let x = l.x.clone().unwrap_or_default();
                let single = self.single.contains(&x);
                cond(
                    rd(self.px[&x].clone()),
                    if l.neg { CmpOp::Le } else { CmpOp::Gt },
                    if single {
                        cst(0)
                    } else {
                        rd(self.qx[&x].clone())
                    },
                )
            }
        }
    }
    fn gc(&self, g: &[Atom]) -> Vec<Cond> {
        let mut v = vec![];
        for a in g {
            match a {
                Atom::Cmp { gt, hi, x, p } => {
                    let left = Operand::Sig(self.pins[p].clone(), Net::Green);
                    let right = cmp_operand(x, p, &self.pins, &self.xs, &self.px);
                    let op = if *gt {
                        if *hi {
                            CmpOp::Gt
                        } else {
                            CmpOp::Le
                        }
                    } else if *hi {
                        CmpOp::Lt
                    } else {
                        CmpOp::Ge
                    };
                    v.push(cond(left, op, right));
                }
                Atom::Pin { pin, hi } => v.push(cond(
                    Operand::Sig(self.pins[pin].clone(), Net::Green),
                    if *hi { CmpOp::Gt } else { CmpOp::Le },
                    cst(0),
                )),
                Atom::Var { x, z } => {
                    let single = self.single.contains(x);
                    v.push(cond(
                        rd(self.px[x].clone()),
                        if *z { CmpOp::Le } else { CmpOp::Gt },
                        if single {
                            cst(0)
                        } else {
                            rd(self.qx[x].clone())
                        },
                    ));
                }
            }
        }
        v
    }
}

/// Compile bundles + a program into the combinator network.
pub fn compile_machine(
    prog: &Program,
    bundles: &[Bundle],
    opts: &CodegenOpts,
) -> Result<Machine, String> {
    let nb = bundles.len();
    // ---- pins and reserved signals
    let mut pins: HashMap<String, Signal> = HashMap::new();
    let mut rs: HashSet<String> = HashSet::new();
    for (k, s) in &prog.ports.ins {
        let sig = parse_signal(s);
        rs.insert(sig.key());
        pins.insert(k.clone(), sig);
    }
    let outs: Vec<OutPort> = prog.ports.outs.clone();
    let wire_o: Vec<&OutPort> = outs.iter().filter(|o| o.wire).collect();
    let mut fw: HashMap<String, Signal> = HashMap::new();
    for o in &wire_o {
        let sig = parse_signal(&o.sig);
        rs.insert(sig.key());
        fw.insert(o.v.clone(), sig);
    }
    let regs = const_registers(prog)?;
    // ---- direct variables; this backend also keeps plain lamp pixels direct
    let mut weight = direct_vars(prog);
    for q in prog.ports.screens.iter().filter(|q| !q.pair) {
        for y in 0..q.h {
            for x in 0..q.w {
                weight.entry(format!("{}_{}_{}", q.name, x, y)).or_insert(1);
            }
        }
    }
    let single: HashSet<String> = weight.keys().cloned().collect();
    let nsig: usize = prog
        .order
        .iter()
        .map(|v| if single.contains(v) { 1 } else { 2 })
        .sum();
    let al = signal_pool(opts.qualities, &rs);
    if 1 + nb + regs.len() + if opts.pack { 0 } else { nsig } > al.len() {
        return Err(format!(
            "too many signals (enable quality variants? {} > {})",
            1 + nsig + nb + regs.len(),
            al.len()
        ));
    }
    // ---- signal assignment
    let mut i0 = 0usize;
    let y = al[i0].clone();
    i0 += 1;
    let mut p_sigs: Vec<Signal> = vec![];
    for _ in 0..nb {
        p_sigs.push(al[i0].clone());
        i0 += 1;
    }
    // variables touched per bundle
    let opv: Vec<HashSet<String>> = bundles
        .iter()
        .map(|bu| {
            let mut t = HashSet::new();
            for o in &bu.ops {
                t.insert(o.x.clone());
            }
            t
        })
        .collect();
    // slots: (var, is_p)
    let mut slots: Vec<(String, bool)> = vec![];
    for v in &prog.order {
        if single.contains(v) {
            slots.push((v.clone(), true));
        } else {
            slots.push((v.clone(), true));
            slots.push((v.clone(), false));
        }
    }
    // PC packing
    let mut used_p = vec![false; nb];
    let mut shared: HashMap<String, i64> = HashMap::new();
    let mut packed: HashMap<(String, bool), Signal> = HashMap::new();
    if opts.pack && nb > 0 {
        if opts.matching {
            let mut edges: Vec<(usize, usize)> = vec![];
            for (si, (v, _)) in slots.iter().enumerate() {
                for j in 0..nb {
                    if !used_p[j] && !opv[j].contains(v) && !fw.contains_key(v) {
                        edges.push((si, j));
                    }
                }
            }
            let matching = crate::pcpack::maximum_matching(slots.len(), nb, &edges);
            for (si, j) in matching {
                let (v, is_p) = &slots[si];

                used_p[j] = true;
                shared.insert(p_sigs[j].key(), ID_BASE + 2 * j as i64 + 2);
                packed.insert((v.clone(), *is_p), p_sigs[j].clone());
            }
        } else {
            let mut ptr = 0usize;
            for (v, is_p) in &slots {
                for t in 0..nb {
                    let j = (ptr + t) % nb;
                    if !used_p[j] && !opv[j].contains(v) && !fw.contains_key(v) {
                        used_p[j] = true;
                        ptr = j + 1;
                        shared.insert(p_sigs[j].key(), ID_BASE + 2 * j as i64 + 2);
                        packed.insert((v.clone(), *is_p), p_sigs[j].clone());
                        break;
                    }
                }
            }
        }
    }
    let mut px: HashMap<String, Signal> = HashMap::new();
    let mut qx: HashMap<String, Signal> = HashMap::new();
    let dummy = |v: &str| Signal::virtual_sig(&format!("__none_{}", v));
    for v in &prog.order {
        let p_sig = match packed.get(&(v.clone(), true)) {
            Some(s) => s.clone(),
            None => {
                match fw.get(v) {
                    Some(s) => s.clone(),
                    None => {
                        if i0 >= al.len() {
                            return Err("too many signals (enable quality variants or raise the screen budget)".into());
                        }
                        let s = al[i0].clone();
                        i0 += 1;
                        s
                    }
                }
            }
        };
        let q_sig = if single.contains(v) {
            dummy(v)
        } else {
            match packed.get(&(v.clone(), false)) {
                Some(s) => s.clone(),
                None => {
                    if i0 >= al.len() {
                        return Err(
                            "too many signals (enable quality variants or raise the screen budget)"
                                .into(),
                        );
                    }
                    let s = al[i0].clone();
                    i0 += 1;
                    s
                }
            }
        };
        px.insert(v.clone(), p_sig);
        qx.insert(v.clone(), q_sig);
    }
    let mut xs: HashMap<String, Signal> = HashMap::new();
    for r in &regs {
        if i0 >= al.len() {
            return Err("too many signals".into());
        }
        xs.insert(r.clone(), al[i0].clone());
        i0 += 1;
    }
    // ---- select ids (insertion order: Y, then per variable p, q)
    let base = ID_BASE + 2 * nb as i64 + 8;
    let mut idv: Vec<(Signal, i64)> = vec![];
    let mut idm: HashMap<String, i64> = HashMap::new();
    let mut q = 0i64;
    idv.push((y.clone(), base + q));
    idm.insert(y.key(), base + q);
    q += 1;
    for v in &prog.order {
        let pk = px[v].key();
        if !shared.contains_key(&pk) {
            idv.push((px[v].clone(), base + q));
            idm.insert(pk, base + q);
            q += 1;
        }
        if !single.contains(v) {
            let qk = qx[v].key();
            if !shared.contains_key(&qk) {
                idv.push((qx[v].clone(), base + q));
                idm.insert(qk, base + q);
                q += 1;
            }
        }
    }
    let cg = Cg {
        p: p_sigs.clone(),
        px: px.clone(),
        qx: qx.clone(),
        idv,
        idm,
        xs: xs.clone(),
        single: single.clone(),
        pins: pins.clone(),
        shared: shared.clone(),
    };
    // ---- lanes
    let mut lan = opts.lanes.max(1);
    for bu in bundles {
        for o in &bu.ops {
            lan = lan.max(o.lane + 1);
        }
    }
    let lt = lan as usize;
    let mut step_of = vec![1i64; lt];
    let mut add: Vec<Vec<Cond>> = vec![vec![]; lt];
    let mut direct: DirectRules = BTreeMap::new();
    let mut nxt: Vec<Cond> = vec![];
    // bootstrap: bundle 0 starts when red Y == 0
    let mut t0 = cg.tgt(0);
    let mut boot = vec![cond(rd(y.clone()), CmpOp::Eq, cst(0))];
    boot.append(&mut t0);
    nxt.extend(term(boot));
    add[0].extend(term(vec![
        cond(rd(y.clone()), CmpOp::Eq, cst(0)),
        cg.sel(&y),
    ]));
    // ---- ops -> conditions
    for (k, bu) in bundles.iter().enumerate() {
        for o in &bu.ops {
            if let Some(&w) = weight.get(&o.x) {
                let mut cs = vec![cg.pc(k)];
                cs.extend(cg.gc(&o.g));
                let value = rd(px[&o.x].clone());
                let (lane, delta) = match &o.k {
                    BOpKind::P { step, lane } => (*lane, *step * w),
                    BOpKind::Q => {
                        cs.push(cond(value, CmpOp::Gt, cst(0)));
                        (0, -w)
                    }
                    BOpKind::T { set, step } => {
                        for l in &o.lits {
                            cs.push(cg.lit(l));
                        }
                        let delta = match step {
                            Some(n) => *n * w,
                            None if *set == Some(true) => {
                                cs.push(cond(value, CmpOp::Le, cst(0)));
                                w
                            }
                            None => {
                                cs.push(cond(value, CmpOp::Gt, cst(0)));
                                -w
                            }
                        };
                        (o.lane, delta)
                    }
                };
                cs.push(cg.sel(&px[&o.x]));
                direct.entry((lane, delta)).or_default().extend(term(cs));
                continue;
            }
            match &o.k {
                BOpKind::T { set, step } => {
                    if let Some(st) = step {
                        let ln = o.lane as usize;
                        if ln < lt {
                            step_of[ln] = *st;
                        }
                        let mut cs = vec![cg.pc(k)];
                        cs.extend(cg.gc(&o.g));
                        for l in &o.lits {
                            cs.push(cg.lit(l));
                        }
                        cs.push(cg.sel(&px[&o.x]));
                        if ln < lt {
                            add[ln].extend(term(cs));
                        }
                        continue;
                    }
                    let set = set.unwrap_or(false);
                    let mut cs = vec![cg.pc(k)];
                    cs.extend(cg.gc(&o.g));
                    for l in &o.lits {
                        cs.push(cg.lit(l));
                    }
                    cs.push(cond(
                        rd(px[&o.x].clone()),
                        if set { CmpOp::Le } else { CmpOp::Gt },
                        rd(qx[&o.x].clone()),
                    ));
                    cs.push(cg.sel(if set { &px[&o.x] } else { &qx[&o.x] }));
                    add[0].extend(term(cs));
                }
                BOpKind::P { step, lane } => {
                    let ln = *lane as usize;
                    if ln < lt {
                        step_of[ln] = *step;
                    }
                    let mut cs = vec![cg.pc(k)];
                    cs.extend(cg.gc(&o.g));
                    cs.push(cg.sel(&px[&o.x]));
                    if ln < lt {
                        add[ln].extend(term(cs));
                    }
                }
                BOpKind::Q => {
                    let mut cs = vec![cg.pc(k)];
                    cs.extend(cg.gc(&o.g));
                    cs.push(cond(rd(px[&o.x].clone()), CmpOp::Gt, rd(qx[&o.x].clone())));
                    cs.push(cg.sel(&qx[&o.x]));
                    step_of[0] = 1;
                    add[0].extend(term(cs));
                }
            }
        }
        for a in &bu.arms {
            if a.t >= 0 {
                let mut cs = vec![cg.pc(k)];
                cs.extend(cg.gc(&a.g));
                cs.extend(cg.tgt(a.t as usize));
                nxt.extend(term(cs));
            }
        }
    }
    // ---- combinators
    let each = Signal::each();
    let cp = Row {
        sig: each.clone(),
        net: Some(Net::Red),
        copy: true,
        k: 0,
    };
    let mut combs: Vec<Comb> = vec![];
    let push_add = |combs: &mut Vec<Comb>, cs: Vec<Cond>, st: i64, retain: bool| {
        let mut rows = vec![];
        if retain {
            rows.push(cp.clone());
        }
        rows.push(Row {
            sig: each.clone(),
            net: None,
            copy: false,
            k: st,
        });
        combs.push(Comb {
            name: String::new(),
            in_red: true,
            in_green: true,
            out: Net::Red,
            conds: cs,
            rows,
            else_rows: if retain { vec![cp.clone()] } else { vec![] },
            rom: false,
        });
    };
    match opts.mode {
        Mode::Fast => {
            push_add(&mut combs, add[0].clone(), step_of[0], true);
            for l in 1..lt {
                if !add[l].is_empty() {
                    push_add(&mut combs, add[l].clone(), step_of[l], false);
                }
            }
        }
        Mode::Safe => {
            for l in 0..lt {
                if !add[l].is_empty() {
                    push_add(&mut combs, add[l].clone(), step_of[l], false);
                }
            }
            combs.push(Comb {
                name: String::new(),
                in_red: true,
                in_green: false,
                out: Net::Red,
                conds: vec![cond(
                    Operand::Sig(each.clone(), Net::Red),
                    CmpOp::Ne,
                    cst(0),
                )],
                rows: vec![cp.clone()],
                else_rows: vec![],
                rom: false,
            });
        }
    }
    combs.push(Comb {
        name: String::new(),
        in_red: true,
        in_green: true,
        out: Net::Green,
        conds: nxt,
        rows: vec![Row {
            sig: each.clone(),
            net: None,
            copy: false,
            k: 1,
        }],
        else_rows: vec![],
        rom: false,
    });
    combs.extend(direct_combs(direct));
    // ---- ROM deciders: one per distinct guard
    let mut rom_rules: Vec<&TickRule> = vec![];
    for x in &prog.ins {
        if let Op::Tick(rules) = x {
            for r in rules {
                if r.rom.is_some() {
                    rom_rules.push(r);
                }
            }
        }
    }
    let rom_net = !rom_rules.is_empty();
    if rom_net {
        if opts.rom_runtime {
            // Optimized: batch ROM rules by guard into shared decoder combs.
            let mut gorder: Vec<String> = vec![];
            let mut gmap: crate::ir::RomGuardMap = HashMap::new();
            for r in rom_rules {
                let key = r
                    .lits
                    .iter()
                    .map(|l| {
                        let mut s = String::new();
                        if l.neg {
                            s.push('!');
                        }
                        if let Some(p) = &l.pin {
                            s.push('@');
                            s.push_str(p);
                            if l.k != 0 {
                                s.push('>');
                                s.push_str(&l.k.to_string());
                            }
                        } else if let Some(x) = &l.x {
                            s.push_str(x);
                        }
                        s
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                let e = gmap.entry(key.clone()).or_insert_with(|| {
                    gorder.push(key.clone());
                    (r.lits.clone(), vec![])
                });
                let w = weight.get(&r.x).copied().unwrap_or(1);
                e.1.push((px[&r.x].clone(), r.rom.unwrap_or(0) * w));
            }
            for key in gorder {
                let (lits, rows) = gmap.remove(&key).unwrap();
                let in_green = lits.iter().any(|l| l.pin.is_some());
                let conds = if lits.is_empty() {
                    vec![cond(rd(y.clone()), CmpOp::Ge, cst(0))]
                } else {
                    term(lits.iter().map(|l| cg.lit(l)).collect())
                };
                combs.push(Comb {
                    name: String::new(),
                    in_red: true,
                    in_green,
                    out: Net::Rom,
                    conds,
                    rows: rows
                        .into_iter()
                        .map(|(s, k)| Row {
                            sig: s,
                            net: None,
                            copy: false,
                            k,
                        })
                        .collect(),
                    else_rows: vec![],
                    rom: true,
                });
            }
        } else {
            // Unoptimized: each ROM rule gets its own separate decoder comb.
            for r in rom_rules {
                let in_green = r.lits.iter().any(|l| l.pin.is_some());
                let conds = if r.lits.is_empty() {
                    vec![cond(rd(y.clone()), CmpOp::Ge, cst(0))]
                } else {
                    term(r.lits.iter().map(|l| cg.lit(l)).collect())
                };
                combs.push(Comb {
                    name: String::new(),
                    in_red: true,
                    in_green,
                    out: Net::Rom,
                    conds,
                    rows: vec![Row {
                        sig: px[&r.x].clone(),
                        net: None,
                        copy: false,
                        k: r.rom.unwrap_or(0) * weight.get(&r.x).copied().unwrap_or(1),
                    }],
                    else_rows: vec![],
                    rom: true,
                });
            }
        }
    }
    // ---- dict (PC signals, constant registers, then select ids)
    let mut dict: Vec<(Signal, i64)> = vec![];
    for (k, s) in p_sigs.iter().enumerate() {
        dict.push((s.clone(), ID_BASE + 2 * k as i64 + 2));
    }
    for r in &regs {
        dict.push((xs[r].clone(), prog.cregs.get(r).copied().unwrap_or(0)));
    }
    for (s, v) in &cg.idv {
        if !cg.shared.contains_key(&s.key()) {
            dict.push((s.clone(), *v));
        }
    }
    let rom_count = combs.iter().filter(|c| c.rom).count();
    let n_comb = combs.len() - rom_count;
    Ok(Machine {
        combs,
        dict,
        bundles: bundles.to_vec(),
        order: prog.order.clone(),
        px,
        qx,
        y,
        p: p_sigs,
        pcq: vec![],
        xs,
        cregs: prog.cregs.clone(),
        single,
        weight,
        pins,
        rom_net,
        outs,
        ports: prog.ports.clone(),
        n_comb,
    })
}
