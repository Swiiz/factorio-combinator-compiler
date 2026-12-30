//! Bundling: schedule the instruction stream into one-tick bundles.
//!
//! Each bundle is one machine tick: a set of parallel data operations plus the
//! branch arms that select the next bundle. Reference `compile()`'s bundler:
//! a greedy walk that cuts at loop heads, conflicting inc/dec, arm limits,
//! tick blocks and parallel-lane overflow.

use crate::ir::*;
use std::collections::{HashMap, HashSet};

pub struct BundleOpts {
    pub ops_cap: usize,
    pub arms_cap: usize,
    pub lanes: u32,
}

impl Default for BundleOpts {
    fn default() -> Self {
        BundleOpts {
            ops_cap: 24,
            arms_cap: 5,
            lanes: 2,
        }
    }
}

/// Mutable state threaded through one path of the bundle walk.
struct Walk {
    g: Vec<Atom>,
    inc: HashMap<String, u32>,
    dec: HashSet<String>,
    f: HashMap<String, String>,
    seen: HashSet<usize>,
    depth: u32,
}

struct Bundler<'a> {
    prog: &'a Program,
    n: usize,
    b: Vec<Bundle>,
    /// instruction index -> bundle index
    bmap: HashMap<usize, usize>,
    loop_head: Vec<bool>,
    jtgt: Vec<bool>,
    /// run length -> extra lane index for fused inc runs
    big: HashMap<i64, u32>,
    /// distinct tick `add` constants -> lane index (1-based)
    adds: Vec<i64>,
    /// distinct stepped adds -> lane index
    add_lanes: HashMap<String, u32>,
    opts: BundleOpts,
}

impl<'a> Bundler<'a> {
    fn res(&self, mut i: usize) -> usize {
        let mut seen = HashSet::new();
        while i < self.n {
            if let Op::Jmp(t) = &self.prog.ins[i] {
                if seen.contains(&i) {
                    break;
                }
                seen.insert(i);
                i = *t;
            } else {
                break;
            }
        }
        i
    }
    fn bi(&mut self, i: usize) -> i32 {
        let i = self.res(i);
        if i >= self.n {
            return -1;
        }
        if let Some(&k) = self.bmap.get(&i) {
            return k as i32;
        }
        let k = self.b.len();
        self.b.push(Bundle {
            e: i,
            ops: vec![],
            arms: vec![],
            sealed: false,
        });
        self.bmap.insert(i, k);
        k as i32
    }
    /// Follow a branch successor: cut at loop heads.
    /// `depth` guards against unbounded recursion on deeply nested conditionals.
    fn wk(&mut self, b: usize, j: usize, w: Walk) {
        if w.depth >= 1000 {
            // too deep: cut the arm rather than risk stack overflow
            self.arm(b, w.g, j);
            return;
        }
        if j < self.n && self.loop_head[j] {
            self.arm(b, w.g, j);
            return;
        }
        self.walk(
            b,
            j,
            Walk {
                depth: w.depth + 1,
                ..w
            },
        );
    }
    fn arm(&mut self, b: usize, g: Vec<Atom>, i: usize) {
        let t = if i >= self.n { -1 } else { self.bi(i) };
        self.b[b].arms.push(Arm { g, t });
    }

    fn walk(&mut self, b: usize, mut i: usize, w: Walk) {
        let Walk {
            mut g,
            mut inc,
            mut dec,
            mut f,
            mut seen,
            depth,
        } = w;
        loop {
            if i >= self.n {
                self.arm(b, g, self.n);
                return;
            }
            let x = self.prog.ins[i].clone();
            let xp = x.clone();
            if seen.contains(&i)
                || self.b[b].sealed
                || self.b[b].ops.len() > self.opts.ops_cap * self.opts.lanes as usize
            {
                self.arm(b, g, i);
                return;
            }
            seen.insert(i);
            match x {
                Op::Jmp(t) => {
                    i = t;
                    continue;
                }
                Op::Halt => {
                    self.arm(b, g, self.n);
                    return;
                }
                Op::Tick(rules) => {
                    if i != self.b[b].e {
                        self.arm(b, g, i);
                        return;
                    }
                    for r in rules {
                        if r.rom.is_some() {
                            continue;
                        }
                        let (lane, step) = if let Some(a) = r.add {
                            let j = match self.adds.iter().position(|x| *x == a) {
                                Some(j) => j,
                                None => {
                                    self.adds.push(a);
                                    self.adds.len() - 1
                                }
                            };
                            (j as u32 + 1, Some(a))
                        } else {
                            (0u32, None)
                        };
                        self.b[b].ops.push(BOp {
                            k: BOpKind::T {
                                set: if r.add.is_some() || r.rom.is_some() {
                                    None
                                } else {
                                    Some(r.set)
                                },
                                step,
                            },
                            x: r.x.clone(),
                            g: g.clone(),
                            lits: r.lits.clone(),
                            lane,
                        });
                    }
                    self.arm(b, g, i + 1);
                    return;
                }
                Op::Add(v, n) => {
                    // a fused increment run: dedicated lane, bundle-start only
                    if n <= 0 {
                        i += 1;
                        continue;
                    }
                    if !self.b[b].ops.is_empty() {
                        self.arm(b, g, i);
                        return;
                    }
                    let key = format!("a{}", n);
                    let ln = match self.add_lanes.get(&key) {
                        Some(l) => *l,
                        None => {
                            if self.add_lanes.len() >= 4 {
                                self.arm(b, g, i);
                                return;
                            }
                            let l = self.opts.lanes + self.add_lanes.len() as u32;
                            self.add_lanes.insert(key, l);
                            l
                        }
                    };
                    self.b[b].ops.push(BOp {
                        k: BOpKind::P { step: n, lane: ln },
                        x: v.clone(),
                        g: g.clone(),
                        lits: vec![],
                        lane: ln,
                    });
                    inc.insert(v.clone(), 1);
                    f.insert(v.clone(), "p".into());
                    self.b[b].sealed = true;
                    i += 1;
                    continue;
                }
                Op::Inc(v) => {
                    if dec.contains(&v) {
                        self.arm(b, g, i);
                        return;
                    }
                    // fused run of inc v (stopping at jump targets)
                    let mut run = 1i64;
                    while i + (run as usize) < self.n {
                        let j = i + run as usize;
                        if let Op::Inc(w) = &self.prog.ins[j] {
                            if w == &v && !self.jtgt[j] {
                                run += 1;
                                continue;
                            }
                        }
                        break;
                    }
                    if run > 1
                        && self.opts.lanes > 1
                        && (self.big.contains_key(&run) || self.big.len() < 4)
                    {
                        if !self.b[b].ops.is_empty() {
                            self.arm(b, g, i);
                            return;
                        }
                        let ln = match self.big.get(&run) {
                            Some(l) => *l,
                            None => {
                                if self.big.len() >= 4 {
                                    self.arm(b, g, i);
                                    return;
                                }
                                let l = self.opts.lanes + self.big.len() as u32;
                                self.big.insert(run, l);
                                l
                            }
                        };
                        self.b[b].ops.push(BOp {
                            k: BOpKind::P {
                                step: run,
                                lane: ln,
                            },
                            x: v.clone(),
                            g: g.clone(),
                            lits: vec![],
                            lane: ln,
                        });
                        *inc.entry(v.clone()).or_insert(0) += 1;
                        f.insert(v.clone(), "p".into());
                        self.b[b].sealed = true;
                        i += run as usize;
                        continue;
                    }
                    let ln = *inc.get(&v).unwrap_or(&0);
                    if ln >= self.opts.lanes {
                        self.arm(b, g, i);
                        return;
                    }
                    self.b[b].ops.push(BOp {
                        k: BOpKind::P { step: 1, lane: ln },
                        x: v.clone(),
                        g: g.clone(),
                        lits: vec![],
                        lane: ln,
                    });
                    inc.insert(v.clone(), ln + 1);
                    f.insert(v.clone(), "p".into());
                    i += 1;
                    continue;
                }
                Op::Dec(v) => {
                    if inc.contains_key(&v) || dec.contains(&v) {
                        self.arm(b, g, i);
                        return;
                    }
                    if f.get(&v) != Some(&"z".to_string()) {
                        self.b[b].ops.push(BOp {
                            k: BOpKind::Q,
                            x: v.clone(),
                            g: g.clone(),
                            lits: vec![],
                            lane: 0,
                        });
                        dec.insert(v.clone());
                        f.insert(v.clone(), String::new());
                    }
                    i += 1;
                    continue;
                }
                Op::Nop => {
                    self.arm(b, g, if i == self.b[b].e { i + 1 } else { i });
                    return;
                }
                Op::Jgtv { x: v, t, p } | Op::Jltv { x: v, t, p } => {
                    let gt = matches!(xp, Op::Jgtv { .. });
                    if !self.prog.ports.ins.iter().any(|(n, _)| *n == p) {
                        // unknown port: cut (the reference throws; we cut safely)
                        self.arm(b, g, i);
                        return;
                    }
                    if inc.contains_key(&v)
                        || dec.contains(&v)
                        || self.b[b].arms.len() >= self.opts.arms_cap
                    {
                        self.arm(b, g, i);
                        return;
                    }
                    let k2 = format!("{}{}{}", if gt { "jgtv" } else { "jltv" }, v, p);
                    if let Some(cur) = f.get(&k2) {
                        i = if cur == "h" { t } else { i + 1 };
                        continue;
                    }
                    let mut g2 = g.clone();
                    g2.push(Atom::Cmp {
                        gt,
                        hi: true,
                        x: v.clone(),
                        p: p.clone(),
                    });
                    let mut f2 = f.clone();
                    f2.insert(k2.clone(), "h".into());
                    let inc2 = inc.clone();
                    let dec2 = dec.clone();
                    let seen2 = seen.clone();
                    self.wk(
                        b,
                        t,
                        Walk {
                            g: g2,
                            inc: inc2,
                            dec: dec2,
                            f: f2,
                            seen: seen2,
                            depth: depth + 1,
                        },
                    );
                    let mut g3 = g.clone();
                    g3.push(Atom::Cmp {
                        gt,
                        hi: false,
                        x: v.clone(),
                        p: p.clone(),
                    });
                    let mut f3 = f.clone();
                    f3.insert(k2, "l".into());
                    g = g3;
                    f = f3;
                    i += 1;
                    continue;
                }
                Op::Jz(v, t) => {
                    let pin = false;
                    let k = v.clone();
                    let tv = "z";
                    let ov = "p";
                    let cur = if !pin && inc.contains_key(&v) {
                        Some("p".to_string())
                    } else {
                        f.get(&k).cloned()
                    };
                    if let Some(c) = cur.filter(|s| !s.is_empty()) {
                        i = if c == tv { t } else { i + 1 };
                        continue;
                    }
                    if dec.contains(&v) || self.b[b].arms.len() >= self.opts.arms_cap {
                        self.arm(b, g, i);
                        return;
                    }
                    let mut g2 = g.clone();
                    g2.push(Atom::Var {
                        x: v.clone(),
                        z: true,
                    });
                    let mut f2 = f.clone();
                    f2.insert(k.clone(), tv.into());
                    let inc2 = inc.clone();
                    let dec2 = dec.clone();
                    let seen2 = seen.clone();
                    self.wk(
                        b,
                        t,
                        Walk {
                            g: g2,
                            inc: inc2,
                            dec: dec2,
                            f: f2,
                            seen: seen2,
                            depth: depth + 1,
                        },
                    );
                    let mut g3 = g.clone();
                    g3.push(Atom::Var {
                        x: v.clone(),
                        z: false,
                    });
                    let mut f3 = f.clone();
                    f3.insert(k, ov.into());
                    g = g3;
                    f = f3;
                    i += 1;
                    continue;
                }
                Op::Jnz(v, t) => {
                    let k = v.clone();
                    let tv = "p";
                    let ov = "z";
                    let cur = if inc.contains_key(&v) {
                        Some("p".to_string())
                    } else {
                        f.get(&k).cloned()
                    };
                    if let Some(c) = cur.filter(|s| !s.is_empty()) {
                        i = if c == tv { t } else { i + 1 };
                        continue;
                    }
                    if dec.contains(&v) || self.b[b].arms.len() >= self.opts.arms_cap {
                        self.arm(b, g, i);
                        return;
                    }
                    let mut g2 = g.clone();
                    g2.push(Atom::Var {
                        x: v.clone(),
                        z: false,
                    });
                    let mut f2 = f.clone();
                    f2.insert(k.clone(), tv.into());
                    let inc2 = inc.clone();
                    let dec2 = dec.clone();
                    let seen2 = seen.clone();
                    self.wk(
                        b,
                        t,
                        Walk {
                            g: g2,
                            inc: inc2,
                            dec: dec2,
                            f: f2,
                            seen: seen2,
                            depth: depth + 1,
                        },
                    );
                    let mut g3 = g.clone();
                    g3.push(Atom::Var {
                        x: v.clone(),
                        z: true,
                    });
                    let mut f3 = f.clone();
                    f3.insert(k, ov.into());
                    g = g3;
                    f = f3;
                    i += 1;
                    continue;
                }
                Op::JPin(pin, t) => {
                    if !self.prog.ports.ins.iter().any(|(n, _)| *n == pin) {
                        self.arm(b, g, i);
                        return;
                    }
                    let k = format!("@{}", pin);
                    let cur = f.get(&k).cloned().filter(|s| !s.is_empty());
                    if let Some(c) = cur.filter(|s| !s.is_empty()) {
                        i = if c == "h" { t } else { i + 1 };
                        continue;
                    }
                    if self.b[b].arms.len() >= self.opts.arms_cap {
                        self.arm(b, g, i);
                        return;
                    }
                    let mut g2 = g.clone();
                    g2.push(Atom::Pin {
                        pin: pin.clone(),
                        hi: true,
                    });
                    let mut f2 = f.clone();
                    f2.insert(k.clone(), "h".into());
                    let inc2 = inc.clone();
                    let dec2 = dec.clone();
                    let seen2 = seen.clone();
                    self.wk(
                        b,
                        t,
                        Walk {
                            g: g2,
                            inc: inc2,
                            dec: dec2,
                            f: f2,
                            seen: seen2,
                            depth: depth + 1,
                        },
                    );
                    let mut g3 = g.clone();
                    g3.push(Atom::Pin {
                        pin: pin.clone(),
                        hi: false,
                    });
                    let mut f3 = f.clone();
                    f3.insert(k, "l".into());
                    g = g3;
                    f = f3;
                    i += 1;
                    continue;
                }
                Op::JnPin(pin, t) => {
                    let k = format!("@{}", pin);
                    let cur = f.get(&k).cloned().filter(|s| !s.is_empty());
                    if let Some(c) = cur.filter(|s| !s.is_empty()) {
                        i = if c == "l" { t } else { i + 1 };
                        continue;
                    }
                    if self.b[b].arms.len() >= self.opts.arms_cap {
                        self.arm(b, g, i);
                        return;
                    }
                    let mut g2 = g.clone();
                    g2.push(Atom::Pin {
                        pin: pin.clone(),
                        hi: false,
                    });
                    let mut f2 = f.clone();
                    f2.insert(k.clone(), "l".into());
                    let inc2 = inc.clone();
                    let dec2 = dec.clone();
                    let seen2 = seen.clone();
                    self.wk(
                        b,
                        t,
                        Walk {
                            g: g2,
                            inc: inc2,
                            dec: dec2,
                            f: f2,
                            seen: seen2,
                            depth: depth + 1,
                        },
                    );
                    let mut g3 = g.clone();
                    g3.push(Atom::Pin {
                        pin: pin.clone(),
                        hi: true,
                    });
                    let mut f3 = f.clone();
                    f3.insert(k, "h".into());
                    g = g3;
                    f = f3;
                    i += 1;
                    continue;
                }
            }
        }
    }
}

/// Bundle a program into one-tick bundles.
pub fn bundle(prog: &Program, opts: &BundleOpts) -> Vec<Bundle> {
    let n = prog.ins.len();
    let mut loop_head = vec![false; n];
    let mut jtgt = vec![false; n];
    for (i, x) in prog.ins.iter().enumerate() {
        let t = match x {
            Op::Jmp(t) => Some(*t),
            Op::Jz(_, t)
            | Op::Jnz(_, t)
            | Op::JPin(_, t)
            | Op::JnPin(_, t)
            | Op::Jgtv { t, .. }
            | Op::Jltv { t, .. } => Some(*t),
            _ => None,
        };
        if let Some(t) = t {
            if t < n {
                jtgt[t] = true;
            }
            if t < i && t < n {
                loop_head[t] = true;
            }
        }
    }
    let mut bd = Bundler {
        prog,
        n,
        b: vec![],
        bmap: HashMap::new(),
        loop_head,
        jtgt,
        big: HashMap::new(),
        adds: vec![],
        add_lanes: HashMap::new(),
        opts: BundleOpts {
            ops_cap: opts.ops_cap,
            arms_cap: opts.arms_cap,
            lanes: opts.lanes,
        },
    };
    let e0 = bd.res(0);
    if e0 >= n {
        return vec![Bundle {
            e: 0,
            ops: vec![],
            arms: vec![],
            sealed: false,
        }];
    }
    bd.bmap.insert(e0, 0);
    bd.b.push(Bundle {
        e: e0,
        ops: vec![],
        arms: vec![],
        sealed: false,
    });
    let mut b = 0;
    while b < bd.b.len() {
        let e = bd.b[b].e;
        bd.walk(
            b,
            e,
            Walk {
                g: vec![],
                inc: HashMap::new(),
                dec: HashSet::new(),
                f: HashMap::new(),
                seen: HashSet::new(),
                depth: 0,
            },
        );
        b += 1;
    }
    bd.b
}
