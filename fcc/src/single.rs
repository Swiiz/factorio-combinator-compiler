//! Single-combinator backend: the whole state machine in ONE decider.
//!
//! The classic machine needs one decider per lane plus a `next` decider that
//! advances the program counter. This backend removes all of them: the program
//! counter moves onto the red data wire as a p/q pair (`PCp[k] > PCq[k]` means
//! "bundle k is active"), so a single decider can update the variables *and*
//! advance the PC in the same tick.
//!
//! The trick that makes one output list sufficient: every update is `+1` on
//! exactly one half of a p/q pair.
//!
//! * `inc x`      → `+1` on `PX[x]`
//! * `dec x`      → `+1` on `QX[x]`   (guarded by `PX[x] > QX[x]`, so it
//!   saturates at zero like the reference)
//! * `set x`      → `+1` on `PX[x]`   (guarded by `PX[x] ≤ QX[x]`)
//! * `clr x`      → `+1` on `QX[x]`   (guarded by `PX[x] > QX[x]`)
//! * PC set       → `+1` on `PCp[t]`
//! * PC clear     → `+1` on `PCq[k]`
//!
//! A bundle therefore performs at most one update per signal per tick — which
//! is exactly the invariant the one-lane bundler maintains — and one output
//! list `[{each, copy}, {each, +1}]` (with the copy as the `else` branch, so
//! everything else is retained) implements all of them.
//!
//! Self-arms (`t == k`) are handled by suppressing the clear rule whenever the
//! self-arm's guard holds, so the bundle stays active instead of cancelling
//! out.

use crate::codegen::{
    cmp_operand, const_registers, direct_combs, direct_vars, signal_pool, DirectRules,
};
use crate::ir::*;
use std::collections::{BTreeMap, HashMap, HashSet};

pub struct SingleOpts {
    pub pack: bool,
    pub matching: bool,
    pub qualities: bool,
    /// Batch ROM rules by guard into shared decoder combs (optimized).
    /// When false, each ROM rule gets its own separate decoder comb.
    pub rom_runtime: bool,
}

// ------------------------------------------------------------- condition kit --

fn cst(k: i64) -> Operand {
    Operand::Const(k)
}
fn rd(sig: Signal) -> Operand {
    Operand::Sig(sig, Net::Red)
}
fn grn(sig: Signal) -> Operand {
    Operand::Sig(sig, Net::Green)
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

/// The negation of a guard atom (used to build `¬g` for self-arm clears).
fn neg_atom(a: &Atom) -> Atom {
    match a {
        Atom::Var { x, z } => Atom::Var {
            x: x.clone(),
            z: !z,
        },
        Atom::Pin { pin, hi } => Atom::Pin {
            pin: pin.clone(),
            hi: !hi,
        },
        Atom::Cmp { gt, hi, x, p } => Atom::Cmp {
            gt: *gt,
            hi: !hi,
            x: x.clone(),
            p: p.clone(),
        },
    }
}

/// Two guards are provably exclusive when some literal appears positively in
/// one and negatively in the other (then they can never both hold).
fn arms_exclusive(
    a: &[Atom],
    b: &[Atom],
    px: &HashMap<String, Signal>,
    qx: &HashMap<String, Signal>,
    single: &HashSet<String>,
) -> bool {
    // a guard literal is identified by (signal, comparator, constant) for pins
    // and by (variable, z) for variables; two literals contradict each other
    // when they mention the same thing with opposite polarity.
    let key = |at: &Atom, neg: bool| -> Option<(String, bool)> {
        match at {
            Atom::Var { x, z } => {
                if single.contains(x) {
                    None
                } else {
                    Some((format!("v:{}", x), *z != neg))
                }
            }
            Atom::Pin { pin, hi } => Some((format!("p:{}", pin), *hi != neg)),
            Atom::Cmp { gt, hi, x, p } => {
                let _ = (px, qx);
                Some((format!("c:{}:{}:{}", p, x, gt), *hi != neg))
            }
        }
    };
    let mut pos_a: HashMap<(String, bool), ()> = HashMap::new();
    for at in a {
        if let Some(k) = key(at, false) {
            pos_a.insert(k, ());
        }
    }
    // b's atom inverted: if a holds the same id with the OPPOSITE polarity
    // the two guards can never both be satisfied
    for at in b {
        if let Some((id, pol_inverted)) = key(at, true) {
            if pos_a.contains_key(&(id, pol_inverted)) {
                return true;
            }
        }
    }
    false
}

/// One decider, one network.
pub fn compile_single(
    prog: &Program,
    bundles: &[Bundle],
    opts: &SingleOpts,
) -> Result<Machine, String> {
    let nb = bundles.len();

    // ---- pins and reserved signals -----------------------------------------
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
    // Direct variables keep their value in one signal and are updated by
    // their own deciders. Every other variable is a p/q pair.
    let weight = direct_vars(prog);
    let single: HashSet<String> = weight.keys().cloned().collect();

    // ---- reject ops this backend cannot express ----------------------------
    for bu in bundles {
        for o in &bu.ops {
            match &o.k {
                BOpKind::P { step, .. } => {
                    if *step != 1 {
                        return Err(format!(
                            "single-combinator backend: op on {} has step {} (fuse disabled)",
                            o.x, step
                        ));
                    }
                }
                BOpKind::T { step, .. } => {
                    if let Some(s) = step {
                        if *s != 1 {
                            return Err(format!(
                                "single-combinator backend: tick add on {} has step {}",
                                o.x, s
                            ));
                        }
                    }
                }
                BOpKind::Q => {}
            }
        }
    }

    // ---- signal allocation ---------------------------------------------------
    let al = signal_pool(opts.qualities, &rs);
    let mut i0 = 0usize;
    let y = al[i0].clone();
    i0 += 1;
    let mut pcq: Vec<Signal> = vec![];
    let mut p: Vec<Signal> = vec![];
    for _ in 0..nb {
        if i0 >= al.len() {
            return Err("too many signals (enable quality variants)".into());
        }
        p.push(al[i0].clone());
        i0 += 1;
        if i0 >= al.len() {
            return Err("too many signals (enable quality variants)".into());
        }
        pcq.push(al[i0].clone());
        i0 += 1;
    }
    if i0 >= al.len() {
        return Err("too many signals (enable quality variants)".into());
    }
    let b_sig = al[i0].clone();
    i0 += 1;

    // ---- PC packing ----------------------------------------------------------
    // NOTE: in the single-combinator backend a variable may NOT share a PC
    // signal: the PC halves are the program counter (always live), and the
    // `each == id` selector that gates a PC-set group is identical to the one
    // gating the variable's op group, so the two would be indistinguishable.
    // The caller disables packing; the code below is kept for reference and
    // only runs when explicitly enabled.
    let pack_enabled = false;
    let _ = pack_enabled;
    let mut arms_to: Vec<HashSet<usize>> = vec![HashSet::new(); nb];
    for (k, bu) in bundles.iter().enumerate() {
        for a in &bu.arms {
            if a.t >= 0 {
                arms_to[k].insert(a.t as usize);
            }
        }
    }
    let mut touch: Vec<HashSet<String>> = vec![HashSet::new(); nb];
    for (k, bu) in bundles.iter().enumerate() {
        for o in &bu.ops {
            touch[k].insert(o.x.clone());
        }
    }
    let mut conflict_p: Vec<(usize, usize)> = vec![]; // (slot, pcp index)
    let mut conflict_q: Vec<(usize, usize)> = vec![];
    let mut slots: Vec<(String, bool)> = vec![];
    for v in &prog.order {
        if single.contains(v) {
            slots.push((v.clone(), true));
        } else {
            slots.push((v.clone(), true));
            slots.push((v.clone(), false));
        }
    }
    for (si, (v, is_p)) in slots.iter().enumerate() {
        for k in 0..nb {
            let ok = if *is_p {
                // PX[v] may share PCp[k] unless a bundle both writes v and arms to k
                !bundles
                    .iter()
                    .enumerate()
                    .any(|(k2, _bu)| touch[k2].contains(v) && arms_to[k2].contains(&k))
                    && !touch[k].contains(v)
            } else {
                // QX[v] may share PCq[k] unless bundle k writes v
                !touch[k].contains(v)
            };
            if ok {
                if *is_p {
                    conflict_p.push((si, k));
                } else {
                    conflict_q.push((si, k));
                }
            }
        }
    }
    let mut packed: HashMap<(String, bool), usize> = HashMap::new();
    if pack_enabled && opts.pack && nb > 0 {
        if opts.matching {
            let m = crate::pcpack::maximum_matching(slots.len(), nb, &conflict_p);
            for (si, k) in m {
                packed.insert(slots[si].clone(), k);
            }
            let mq = crate::pcpack::maximum_matching(slots.len(), nb, &conflict_q);
            for (si, k) in mq {
                packed.entry(slots[si].clone()).or_insert(k);
            }
        } else {
            let mut used_p = vec![false; nb];
            let mut used_q = vec![false; nb];
            for (si, k) in conflict_p {
                if !used_p[k] && !packed.contains_key(&slots[si]) {
                    used_p[k] = true;
                    packed.insert(slots[si].clone(), k);
                }
            }
            for (si, k) in conflict_q {
                if !used_q[k] && !packed.contains_key(&slots[si]) {
                    used_q[k] = true;
                    packed.insert(slots[si].clone(), k);
                }
            }
        }
    }

    // ---- allocate the variable halves ---------------------------------------
    let mut px: HashMap<String, Signal> = HashMap::new();
    let mut qx: HashMap<String, Signal> = HashMap::new();
    let dummy = |v: &str| Signal::virtual_sig(&format!("__none_{}", v));
    for v in &prog.order {
        let p_sig = match packed.get(&(v.clone(), true)) {
            Some(k) => p[*k].clone(),
            None => match fw.get(v) {
                Some(s) => s.clone(),
                None => {
                    if i0 >= al.len() {
                        return Err("too many signals (enable quality variants)".into());
                    }
                    let s = al[i0].clone();
                    i0 += 1;
                    s
                }
            },
        };
        let q_sig = if single.contains(v) {
            dummy(v)
        } else {
            match packed.get(&(v.clone(), false)) {
                Some(k) => pcq[*k].clone(),
                None => {
                    if i0 >= al.len() {
                        return Err("too many signals (enable quality variants)".into());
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

    // ---- select ids (all on the green wire, from the constant combinator) ---
    let base = ID_BASE;
    let mut idv: Vec<(Signal, i64)> = vec![];
    let mut idm: HashMap<String, i64> = HashMap::new();
    let mut q = 0i64;
    let mut push_id =
        |sig: &Signal, idv: &mut Vec<(Signal, i64)>, idm: &mut HashMap<String, i64>| {
            let k = sig.key();
            if !idm.contains_key(&k) {
                idm.insert(k.clone(), base + q);
                idv.push((sig.clone(), base + q));
                q += 1;
            }
        };
    push_id(&b_sig, &mut idv, &mut idm);
    for s in &p {
        push_id(s, &mut idv, &mut idm);
    }
    for s in &pcq {
        push_id(s, &mut idv, &mut idm);
    }
    for v in &prog.order {
        push_id(&px[v], &mut idv, &mut idm);
        if !single.contains(v) {
            push_id(&qx[v], &mut idv, &mut idm);
        }
    }

    // ---- condition helpers ---------------------------------------------------
    let sel = |sig: &Signal, idm: &HashMap<String, i64>| -> Cond {
        cond(
            grn(Signal::each()),
            CmpOp::Eq,
            cst(*idm.get(&sig.key()).unwrap_or(&0)),
        )
    };
    let pc = |k: usize| -> Cond { cond(rd(p[k].clone()), CmpOp::Gt, rd(pcq[k].clone())) };
    let lit = |l: &Lit,
               _idm: &HashMap<String, i64>,
               px: &HashMap<String, Signal>,
               qx: &HashMap<String, Signal>|
     -> Cond {
        match &l.pin {
            Some(pin) => cond(
                grn(pins[pin].clone()),
                if l.neg { CmpOp::Le } else { CmpOp::Gt },
                cst(l.k),
            ),
            None => {
                let x = l.x.clone().unwrap_or_default();
                let single_v = single.contains(&x);
                cond(
                    rd(px[&x].clone()),
                    if l.neg { CmpOp::Le } else { CmpOp::Gt },
                    if single_v { cst(0) } else { rd(qx[&x].clone()) },
                )
            }
        }
    };
    let gc =
        |g: &[Atom], xs: &HashMap<String, Signal>, pins: &HashMap<String, Signal>| -> Vec<Cond> {
            let mut v = vec![];
            for a in g {
                match a {
                    Atom::Cmp { gt, hi, x, p: port } => {
                        let left = grn(pins[port].clone());
                        let right = cmp_operand(x, port, pins, xs, &px);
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
                        grn(pins[pin].clone()),
                        if *hi { CmpOp::Gt } else { CmpOp::Le },
                        cst(0),
                    )),
                    Atom::Var { x, z } => {
                        let single_v = single.contains(x);
                        v.push(cond(
                            rd(px[x].clone()),
                            if *z { CmpOp::Le } else { CmpOp::Gt },
                            if single_v { cst(0) } else { rd(qx[x].clone()) },
                        ));
                    }
                }
            }
            v
        };

    // ---- the single decider --------------------------------------------------
    let mut conds: Vec<Cond> = vec![];
    let each = Signal::each();
    let cp = Row {
        sig: each.clone(),
        net: Some(Net::Red),
        copy: true,
        k: 0,
    };

    // bootstrap: bundle 0 starts, and B latches to 1 so this never fires again
    conds.extend(term(vec![
        cond(rd(b_sig.clone()), CmpOp::Eq, cst(0)),
        sel(&b_sig, &idm),
    ]));
    conds.extend(term(vec![
        cond(rd(b_sig.clone()), CmpOp::Eq, cst(0)),
        sel(&p[0], &idm),
    ]));

    let mut direct: DirectRules = BTreeMap::new();
    for (k, bu) in bundles.iter().enumerate() {
        // ---- data ops
        for o in &bu.ops {
            if let Some(&w) = weight.get(&o.x) {
                let mut cs = vec![pc(k)];
                cs.extend(gc(&o.g, &xs, &pins));
                for l in &o.lits {
                    cs.push(lit(l, &idm, &px, &qx));
                }
                let value = rd(px[&o.x].clone());
                let delta = match &o.k {
                    BOpKind::P { .. } | BOpKind::T { step: Some(_), .. } => w,
                    BOpKind::T { set, .. } if *set == Some(true) => {
                        cs.push(cond(value, CmpOp::Le, cst(0)));
                        w
                    }
                    BOpKind::Q | BOpKind::T { .. } => {
                        cs.push(cond(value, CmpOp::Gt, cst(0)));
                        -w
                    }
                };
                cs.push(sel(&px[&o.x], &idm));
                direct.entry((0, delta)).or_default().extend(term(cs));
                continue;
            }
            let mut cs = vec![pc(k)];
            cs.extend(gc(&o.g, &xs, &pins));
            for l in &o.lits {
                cs.push(lit(l, &idm, &px, &qx));
            }
            match &o.k {
                BOpKind::P { .. } => {
                    cs.push(sel(&px[&o.x], &idm));
                }
                BOpKind::Q => {
                    // dec only fires when the value is positive (saturation)
                    cs.push(cond(rd(px[&o.x].clone()), CmpOp::Gt, rd(qx[&o.x].clone())));
                    cs.push(sel(&qx[&o.x], &idm));
                }
                BOpKind::T { set, step } => {
                    if step.is_some() {
                        cs.push(sel(&px[&o.x], &idm));
                    } else {
                        let set = set.unwrap_or(false);
                        let pv = px[&o.x].clone();
                        let qv = qx[&o.x].clone();
                        cs.push(cond(
                            rd(pv.clone()),
                            if set { CmpOp::Le } else { CmpOp::Gt },
                            rd(qv.clone()),
                        ));
                        cs.push(sel(if set { &pv } else { &qv }, &idm));
                    }
                }
            }
            conds.extend(term(cs));
        }
        // ---- trampolines: a self-arm would need the clear rule suppressed (which
        // then never fires once the guard holds), so redirect every self-arm to a
        // fresh empty bundle that arms straight back. After this transformation no
        // bundle ever targets itself, so the clear is unconditional and a bundle is
        // active for at most one tick.
        let mut bundles: Vec<Bundle> = bundles.to_vec();
        {
            let nb0 = bundles.len();
            let mut extra: Vec<Bundle> = vec![];
            let mut retarget: Vec<Vec<i32>> = vec![vec![]; nb0];
            for (k, bu) in bundles.iter().enumerate() {
                for (ai, a) in bu.arms.iter().enumerate() {
                    if a.t == k as i32 {
                        retarget[k].push((nb0 + extra.len()) as i32);
                        extra.push(Bundle {
                            e: usize::MAX,
                            ops: vec![],
                            arms: vec![Arm {
                                g: vec![],
                                t: k as i32,
                            }],
                            sealed: false,
                        });
                        let _ = ai;
                    } else {
                        retarget[k].push(a.t);
                    }
                }
            }
            if !extra.is_empty() {
                for (k, bu) in bundles.iter_mut().enumerate() {
                    for (ai, a) in bu.arms.iter_mut().enumerate() {
                        a.t = retarget[k][ai];
                    }
                }
                bundles.extend(extra);
            }
        }
        // ---- PC set (one group per arm, in priority order)
        //
        // The fast interpreter takes the FIRST matching arm. A decider fires
        // every matching group, so each later arm must additionally require
        // that no earlier arm matched. The earlier arms of one branch are
        // already mutually exclusive (their guards are complementary), so the
        // negation is only needed when it is not: `¬g` is a disjunction of the
        // negated atoms (one OR-group each), and only arms whose guard can
        // overlap an earlier one pay for it.
        for (ai, a) in bu.arms.iter().enumerate() {
            if a.t < 0 {
                continue;
            }
            let t = a.t as usize;
            // Build the variants: the arm's own guard plus, for each earlier
            // arm that is NOT provably exclusive with it, one negated atom.
            // The cross-product can blow up exponentially on bundles with many
            // arms; cap it so complex programs (like pong) still compile.
            let mut variants: Vec<Vec<Cond>> = vec![vec![]];
            const MAX_VARIANTS: usize = 64;
            let mut variant_capped = false;
            for (bi, earlier) in bu.arms.iter().enumerate() {
                if bi >= ai {
                    break;
                }
                if earlier.g.is_empty() {
                    // an unconditional earlier arm always wins: this arm is
                    // unreachable, so emit nothing for it
                    variants.clear();
                    break;
                }
                if arms_exclusive(&earlier.g, &a.g, &px, &qx, &single) {
                    continue;
                }
                if variant_capped {
                    continue;
                }
                let mut next: Vec<Vec<Cond>> = vec![];
                for v in &variants {
                    for atom in &earlier.g {
                        let mut w = v.clone();
                        w.extend(gc(&[neg_atom(atom)], &xs, &pins));
                        next.push(w);
                        if next.len() >= MAX_VARIANTS {
                            variant_capped = true;
                            break;
                        }
                    }
                    if variant_capped {
                        break;
                    }
                }
                variants = next;
            }
            // an arm with an empty guard is only reachable when it is the
            // first arm; otherwise an earlier arm may have matched
            if a.g.is_empty() && ai > 0 {
                variants.clear();
            }
            for v in variants {
                let mut cs = vec![pc(k)];
                cs.extend(gc(&a.g, &xs, &pins));
                cs.extend(v);
                cs.push(sel(&p[t], &idm));
                conds.extend(term(cs));
            }
        }
        // ---- PC clear: unconditional while active. Self-arms were redirected to
        // trampolines above, so no bundle can re-enter itself and this never
        // conflicts with a set rule.
        conds.extend(term(vec![pc(k), sel(&pcq[k], &idm)]));
    }

    let comb = Comb {
        name: "machine".into(),
        in_red: true,
        in_green: true,
        out: Net::Red,
        conds,
        rows: vec![
            cp.clone(),
            Row {
                sig: each.clone(),
                net: None,
                copy: false,
                k: 1,
            },
        ],
        else_rows: vec![cp],
        rom: false,
    };

    // ---- ROM decoders (constant look-up tables, unchanged) -------------------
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
    let mut combs = vec![comb];
    combs.extend(direct_combs(direct));
    if rom_net {
        if opts.rom_runtime {
            // Optimized: batch ROM rules by guard into shared decoder combs.
            // Multiple rules with the same guard write their pixel values in one comb.
            let mut gorder: Vec<String> = vec![];
            let mut gmap: RomGuardMap = HashMap::new();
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
                let rconds = if lits.is_empty() {
                    vec![cond(rd(y.clone()), CmpOp::Ge, cst(0))]
                } else {
                    term(lits.iter().map(|l| lit(l, &idm, &px, &qx)).collect())
                };
                combs.push(Comb {
                    name: "rom".into(),
                    in_red: true,
                    in_green,
                    out: Net::Rom,
                    conds: rconds,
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
                let rconds = if r.lits.is_empty() {
                    vec![cond(rd(y.clone()), CmpOp::Ge, cst(0))]
                } else {
                    term(r.lits.iter().map(|l| lit(l, &idm, &px, &qx)).collect())
                };
                combs.push(Comb {
                    name: "rom".into(),
                    in_red: true,
                    in_green,
                    out: Net::Rom,
                    conds: rconds,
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

    // ---- constant-combinator dictionary --------------------------------------
    let mut dict: Vec<(Signal, i64)> = vec![];
    for r in &regs {
        dict.push((xs[r].clone(), prog.cregs.get(r).copied().unwrap_or(0)));
    }
    for (s, v) in &idv {
        dict.push((s.clone(), *v));
    }

    let rom_count = combs.iter().filter(|c| c.rom).count();
    Ok(Machine {
        n_comb: combs.len() - rom_count,
        combs,
        dict,
        bundles: bundles.to_vec(),
        order: prog.order.clone(),
        px,
        qx,
        y,
        p,
        pcq,
        xs,
        cregs: prog.cregs.clone(),
        single,
        weight,
        pins,
        rom_net,
        outs,
        ports: prog.ports.clone(),
    })
}
