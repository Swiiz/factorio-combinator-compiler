//! The assembly optimizer: forward constant/zero dataflow, liveness, and the
//! peephole dictionary. These are the underlying analyses that the
//! `const_prop`, `range_infer`, `dce`, `peephole_dp`, `jump_thread` and
//! `live_range_split` passes drive.
//!
//! Exact: only work whose result is never observed is removed.

use crate::ir::*;
use std::collections::{HashMap, HashSet};

pub const BR_OPS: u32 = 1 << 0; // branches
pub const THREAD: u32 = 1 << 1; // jump threading / jz-to-next
pub const FOLD: u32 = 1 << 2; // folded branches (const_prop)
pub const INVERT: u32 = 1 << 3; // jz/jnz inversion
pub const CLEAR1: u32 = 1 << 4; // clear/restore elimination (jmp loop)
pub const CLEAR2: u32 = 1 << 5; // clear/restore elimination (inc loop)
pub const DEC0: u32 = 1 << 6; // dec of a known-0
pub const DEAD: u32 = 1 << 7; // dead inc/dec removal

/// Abstract value of a variable at a program point (None = unknown).
pub type Known = HashMap<String, i64>;

/// Successors of instruction i in the CFG.
pub fn succ(ins: &[Op], i: usize) -> Vec<usize> {
    let n = ins.len();
    let j = |k: usize| -> Vec<usize> {
        if k < n {
            vec![k]
        } else {
            vec![]
        }
    };
    match &ins[i] {
        Op::Nop | Op::Inc(_) | Op::Dec(_) | Op::Add(..) | Op::Tick(_) => j(i + 1),
        Op::Halt => vec![],
        Op::Jmp(t) => {
            if *t < n {
                vec![*t]
            } else {
                vec![]
            }
        }
        Op::Jz(_, t)
        | Op::Jnz(_, t)
        | Op::JPin(_, t)
        | Op::JnPin(_, t)
        | Op::Jgtv { t, .. }
        | Op::Jltv { t, .. } => {
            let mut v = j(i + 1);
            if *t < n && !v.contains(t) {
                v.push(*t);
            }
            v
        }
    }
}

/// Sentinel meaning "no abstract value" in the dataflow state vector.
pub const UNKNOWN: i64 = i64::MIN;

/// Interned state for the forward constant/zero dataflow: one `i64` per
/// variable, `UNKNOWN` meaning "no information". Interning keeps the
/// work-list states cheap to clone (a `memcpy`) and cheap to meet (a
/// word-parallel scan), which is what makes large programs tractable.
struct Df {
    idx: HashMap<String, usize>,
    names: Vec<String>,
}

impl Df {
    fn new(prog: &Program) -> Df {
        let mut idx: HashMap<String, usize> = HashMap::new();
        let mut names: Vec<String> = Vec::new();
        let add = |v: &str, idx: &mut HashMap<String, usize>, names: &mut Vec<String>| {
            if !idx.contains_key(v) {
                idx.insert(v.to_string(), names.len());
                names.push(v.to_string());
            }
        };
        for v in &prog.order {
            add(v, &mut idx, &mut names);
        }
        for x in &prog.ins {
            match x {
                Op::Inc(v)
                | Op::Dec(v)
                | Op::Add(v, _)
                | Op::Jz(v, _)
                | Op::Jnz(v, _)
                | Op::JPin(v, _)
                | Op::JnPin(v, _)
                | Op::Jgtv { x: v, .. }
                | Op::Jltv { x: v, .. } => add(v, &mut idx, &mut names),
                Op::Tick(rules) => {
                    for r in rules {
                        add(&r.x, &mut idx, &mut names);
                        for l in &r.lits {
                            if let Some(x) = &l.x {
                                add(x, &mut idx, &mut names);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        Df { idx, names }
    }
    #[inline]
    fn n(&self) -> usize {
        self.names.len()
    }
    /// The entry state: every `order` variable is 0, everything else unknown.
    fn init(&self, prog: &Program) -> Vec<i64> {
        let mut st = vec![UNKNOWN; self.n()];
        for v in &prog.order {
            let i = self.idx[v];
            st[i] = 0;
        }
        st
    }
    /// Vector meet (intersection of known values).
    #[inline]
    fn meet_v(a: &[i64], b: &[i64]) -> Vec<i64> {
        a.iter()
            .zip(b.iter())
            .map(|(x, y)| if x == y { *x } else { UNKNOWN })
            .collect()
    }
    fn materialise(&self, st: &[i64]) -> Known {
        let mut m = Known::with_capacity(st.len());
        for (i, v) in st.iter().enumerate() {
            if *v != UNKNOWN {
                m.insert(self.names[i].clone(), *v);
            }
        }
        m
    }
}

/// Forward constant/zero dataflow over the CFG (the reference `optAsm` IN).
pub fn dataflow(prog: &Program) -> Vec<Option<Known>> {
    let n = prog.ins.len();
    let mut inn: Vec<Option<Known>> = vec![None; n];
    if n == 0 {
        return inn;
    }
    let df = Df::new(prog);
    let nv = df.n();
    let vi = |v: &str| df.idx[v];
    // work-list over vector states
    let mut st: Vec<Option<Vec<i64>>> = vec![None; n];
    st[0] = Some(df.init(prog));
    let mut inq = vec![false; n];
    let mut q = std::collections::VecDeque::from([0usize]);
    inq[0] = true;
    while let Some(i) = q.pop_front() {
        inq[i] = false;
        let s = st[i].clone().unwrap();
        if s.len() != nv {
            // defensive: a state must cover every interned variable
            continue;
        }
        let xop = &prog.ins[i];
        if let Op::Halt = xop {
            continue;
        }
        let push = |j: usize,
                    ns: Vec<i64>,
                    st: &mut Vec<Option<Vec<i64>>>,
                    inq: &mut Vec<bool>,
                    q: &mut std::collections::VecDeque<usize>| {
            if j >= n {
                return;
            }
            let changed = match &st[j] {
                // allocate-free change detection: meet into a scratch vector
                None => true,
                Some(o) => {
                    let mut diff = false;
                    for (a, b) in o.iter().zip(ns.iter()) {
                        if *a != *b && *a != UNKNOWN {
                            diff = true;
                            break;
                        }
                    }
                    diff
                }
            };
            if changed {
                let m = match &st[j] {
                    None => ns,
                    Some(o) => Df::meet_v(o, &ns),
                };
                st[j] = Some(m);
                if !inq[j] {
                    inq[j] = true;
                    q.push_back(j);
                }
            }
        };
        match xop {
            Op::Nop => push(i + 1, s.clone(), &mut st, &mut inq, &mut q),
            Op::Jmp(t) => push(*t, s.clone(), &mut st, &mut inq, &mut q),
            Op::Jz(x, t) | Op::Jnz(x, t) => {
                let zero = matches!(xop, Op::Jz(_, _));
                let k = s[vi(x)];
                let mut t_map = s.clone();
                let mut f_map = s.clone();
                if zero {
                    t_map[vi(x)] = 0;
                    f_map[vi(x)] = UNKNOWN;
                } else {
                    t_map[vi(x)] = UNKNOWN;
                    f_map[vi(x)] = 0;
                }
                if k != UNKNOWN {
                    if (zero && k != 0) || (!zero && k == 0) {
                        push(i + 1, f_map, &mut st, &mut inq, &mut q);
                        continue;
                    }
                    if (zero && k == 0) || (!zero && k > 0) {
                        push(*t, t_map, &mut st, &mut inq, &mut q);
                        continue;
                    }
                }
                push(*t, t_map, &mut st, &mut inq, &mut q);
                push(i + 1, f_map, &mut st, &mut inq, &mut q);
            }
            Op::Jgtv { x, t, .. } | Op::Jltv { x, t, .. } => {
                // `port < 0` never holds; `port > 0` depends on the input
                if s[vi(x)] == 0 && matches!(xop, Op::Jltv { .. }) {
                    push(i + 1, s.clone(), &mut st, &mut inq, &mut q);
                    continue;
                }
                let mut m = s.clone();
                m[vi(x)] = UNKNOWN;
                push(*t, m.clone(), &mut st, &mut inq, &mut q);
                push(i + 1, s.clone(), &mut st, &mut inq, &mut q);
            }
            Op::JPin(_, t) | Op::JnPin(_, t) => {
                push(*t, s.clone(), &mut st, &mut inq, &mut q);
                push(i + 1, s.clone(), &mut st, &mut inq, &mut q);
            }
            Op::Tick(rules) => {
                let mut ns = s.clone();
                for r in rules {
                    ns[vi(&r.x)] = UNKNOWN;
                }
                push(i + 1, ns, &mut st, &mut inq, &mut q);
            }
            Op::Inc(x) => {
                let mut ns = s.clone();
                let v = s[vi(x)];
                if v != UNKNOWN {
                    ns[vi(x)] = v + 1;
                }
                push(i + 1, ns, &mut st, &mut inq, &mut q);
            }
            Op::Dec(x) => {
                let mut ns = s.clone();
                let v = s[vi(x)];
                if v != UNKNOWN {
                    ns[vi(x)] = if v > 0 { v - 1 } else { 0 };
                }
                push(i + 1, ns, &mut st, &mut inq, &mut q);
            }
            Op::Add(x, k) => {
                let mut ns = s.clone();
                let v = s[vi(x)];
                if v != UNKNOWN {
                    ns[vi(x)] = v + k;
                }
                push(i + 1, ns, &mut st, &mut inq, &mut q);
            }
            _ => {}
        }
    }
    for i in 0..n {
        inn[i] = st[i].as_ref().map(|s| df.materialise(s));
    }
    inn
}

/// Bit-set over interned variable indices (one word per 64 variables).
#[derive(Clone)]
pub struct Bits {
    w: Vec<u64>,
}
impl Bits {
    /// Is the interned variable `i` a member?
    #[inline]
    pub fn contains_idx(&self, i: usize) -> bool {
        if i / 64 >= self.w.len() {
            return false;
        }
        self.w[i / 64] & (1u64 << (i % 64)) != 0
    }
    /// The set bits as interned indices.
    pub fn indices(&self) -> Vec<usize> {
        let mut v = Vec::new();
        for (wi, w) in self.w.iter().enumerate() {
            let mut m = *w;
            while m != 0 {
                let b = m.trailing_zeros() as usize;
                v.push(wi * 64 + b);
                m &= m - 1;
            }
        }
        v
    }
    fn new(n: usize) -> Bits {
        Bits {
            w: vec![0u64; n.div_ceil(64)],
        }
    }
    #[inline]
    fn set(&mut self, i: usize) {
        self.w[i / 64] |= 1u64 << (i % 64);
    }
    #[inline]
    fn get(&self, i: usize) -> bool {
        self.w[i / 64] & (1u64 << (i % 64)) != 0
    }
    #[inline]
    fn union_from(&mut self, o: &Bits) {
        for (a, b) in self.w.iter_mut().zip(o.w.iter()) {
            *a |= *b;
        }
    }
    #[inline]
    fn clear(&mut self, i: usize) {
        self.w[i / 64] &= !(1u64 << (i % 64));
    }
    #[inline]
    fn set_zero(&mut self) {
        for w in self.w.iter_mut() {
            *w = 0;
        }
    }
    #[inline]
    fn set_words(&mut self, o: &Bits) {
        for (a, b) in self.w.iter_mut().zip(o.w.iter()) {
            *a = *b;
        }
    }
    #[inline]
    fn clone_from_buf(&mut self, o: &Bits) {
        for (a, b) in self.w.iter_mut().zip(o.w.iter()) {
            *a = *b;
        }
    }
    fn changed_vs(&self, o: &Bits) -> bool {
        self.w.iter().zip(o.w.iter()).any(|(a, b)| a != b)
    }
}

/// Backward liveness analysis over interned bitsets. Returns the interned
/// variable names, the live-in bitsets and the live-out bitsets.
pub fn liveness_bits(
    prog: &Program,
    out_live: &HashSet<String>,
) -> (Vec<String>, Vec<Bits>, Vec<Bits>) {
    let n = prog.ins.len();
    if n == 0 {
        return (Vec::new(), Vec::new(), Vec::new());
    }
    // intern every variable that can appear in a def/use
    let mut idx: HashMap<String, usize> = HashMap::new();
    let vid = |v: &str, idx: &mut HashMap<String, usize>| -> usize {
        let next = idx.len();
        *idx.entry(v.to_string()).or_insert(next)
    };
    for v in &prog.order {
        vid(v, &mut idx);
    }
    for x in &prog.ins {
        match x {
            Op::Inc(v)
            | Op::Dec(v)
            | Op::Add(v, _)
            | Op::Jz(v, _)
            | Op::Jnz(v, _)
            | Op::JPin(v, _)
            | Op::JnPin(v, _)
            | Op::Jgtv { x: v, .. }
            | Op::Jltv { x: v, .. } => {
                vid(v, &mut idx);
            }
            Op::Tick(rules) => {
                for r in rules {
                    vid(&r.x, &mut idx);
                    for l in &r.lits {
                        if let Some(x) = &l.x {
                            vid(x, &mut idx);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let nv = idx.len();
    let iv = |v: &str| idx[v];
    // per-instruction def/use masks
    let mut defs: Vec<Option<usize>> = vec![None; n];
    let mut uses: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut tick_uses: Vec<Vec<usize>> = vec![Vec::new(); n];
    let out_bits = {
        let mut b = Bits::new(nv);
        for v in out_live {
            if let Some(&i) = idx.get(v) {
                b.set(i);
            }
        }
        b
    };
    for i in 0..n {
        let x = &prog.ins[i];
        match x {
            Op::Inc(v) | Op::Dec(v) | Op::Add(v, _) => {
                defs[i] = Some(iv(v));
                uses[i].push(iv(v));
            }
            Op::Jz(v, _) | Op::Jnz(v, _) | Op::Jgtv { x: v, .. } | Op::Jltv { x: v, .. } => {
                uses[i].push(iv(v));
            }
            Op::JPin(..) | Op::JnPin(..) => {}
            Op::Tick(rules) => {
                for r in rules {
                    tick_uses[i].push(iv(&r.x));
                    for l in &r.lits {
                        if let Some(x) = &l.x {
                            tick_uses[i].push(iv(x));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let mut live_in: Vec<Bits> = (0..n).map(|_| Bits::new(nv)).collect();
    let mut live_out: Vec<Bits> = (0..n).map(|_| Bits::new(nv)).collect();
    // predecessor-free forward pass in reverse index order is only correct when
    // every back edge is honoured, so memoise the successor lists once.
    let succs: Vec<Vec<usize>> = (0..n).map(|i| succ(&prog.ins, i)).collect();
    let mut buf = Bits::new(nv);
    let mut buf2 = Bits::new(nv);
    loop {
        let mut changed = false;
        for i in (0..n).rev() {
            // out = union of the live-in sets of the *successors* only; an instruction
            // with no successor has an empty out-set (matching the reference)
            let sc = &succs[i];
            if sc.is_empty() {
                buf.set_zero();
            } else {
                buf.set_words(&live_in[sc[0]]);
                for j in &sc[1..] {
                    buf.union_from(&live_in[*j]);
                }
            }
            buf2.clone_from_buf(&buf);
            if let Some(d) = defs[i] {
                buf2.clear(d);
            }
            // not in out_live => must survive the tick (reference semantics)
            for u in &uses[i] {
                if !out_bits.get(*u) {
                    buf2.set(*u);
                }
            }
            for u in &tick_uses[i] {
                if !out_bits.get(*u) {
                    buf2.set(*u);
                }
            }
            if buf2.changed_vs(&live_in[i]) || buf.changed_vs(&live_out[i]) {
                changed = true;
                live_in[i].clone_from_buf(&buf2);
                live_out[i].clone_from_buf(&buf);
            }
        }
        if !changed {
            break;
        }
    }
    // materialise the interned names and hand back the bitsets
    let names: Vec<String> = {
        let mut v: Vec<(&str, usize)> = idx.iter().map(|(k, x)| (k.as_str(), *x)).collect();
        v.sort_by_key(|(_, i)| *i);
        v.into_iter().map(|(k, _)| k.to_string()).collect()
    };
    (names, live_in, live_out)
}

/// Backward liveness analysis, materialised as string sets.
pub fn liveness(
    prog: &Program,
    out_live: &HashSet<String>,
) -> (Vec<HashSet<String>>, Vec<HashSet<String>>) {
    let (names, li, lo) = liveness_bits(prog, out_live);
    let n = prog.ins.len();
    let mut a: Vec<HashSet<String>> = vec![HashSet::new(); n];
    let mut b: Vec<HashSet<String>> = vec![HashSet::new(); n];
    let fill = |bs: &Bits, out: &mut HashSet<String>| {
        for (wi, w) in bs.w.iter().enumerate() {
            let mut m = *w;
            while m != 0 {
                let k = m.trailing_zeros() as usize;
                out.insert(names[wi * 64 + k].clone());
                m &= m - 1;
            }
        }
    };
    for i in 0..n {
        fill(&li[i], &mut a[i]);
        fill(&lo[i], &mut b[i]);
    }
    (a, b)
}

/// One peephole round. Returns (new program, changed).
pub fn peephole_round(prog: &Program, mask: u32, out_live: &HashSet<String>) -> (Program, bool) {
    let n = prog.ins.len();
    let inn = dataflow(prog);
    let (lv_names, lv_in, lv_out) = liveness_bits(prog, out_live);
    let lv_idx: HashMap<&str, usize> = lv_names
        .iter()
        .enumerate()
        .map(|(i, s)| (s.as_str(), i))
        .collect();
    let mut removed = vec![false; n];
    let mut repl: HashMap<usize, Op> = HashMap::new();
    let mut any = false;
    // live_at over the bitsets: name -> interned index, then a bit test
    let live_at = |j: usize, v: &str| -> bool {
        if out_live.contains(v) {
            return true;
        }
        if j >= n {
            return false;
        }
        match lv_idx.get(v) {
            Some(&k) => lv_in[j].contains_idx(k),
            None => false,
        }
    };
    for i in 0..n {
        let unreachable_mask = mask & 1 != 0;
        if inn[i].is_none() {
            if unreachable_mask {
                removed[i] = true;
                any = true;
            }
            continue;
        }
        let x = prog.ins[i].clone();
        let s: Known = inn[i].clone().unwrap();
        if let Op::Nop = x {
            if mask & 1 != 0 {
                removed[i] = true;
                any = true;
            }
            continue;
        }
        if let Op::Jmp(t) = x {
            if mask & THREAD != 0 {
                // follow jmp chains
                let mut tt = t;
                let mut seen = HashSet::new();
                let mut guard = 0;
                while tt < n
                    && matches!(prog.ins[tt], Op::Jmp(_))
                    && !removed[tt]
                    && !seen.contains(&tt)
                    && guard < 1000
                {
                    seen.insert(tt);
                    guard += 1;
                    if let Op::Jmp(t2) = prog.ins[tt] {
                        tt = t2;
                    }
                }
                if tt != t {
                    repl.insert(i, Op::Jmp(tt));
                    any = true;
                }
                if t == i + 1 {
                    removed[i] = true;
                    any = true;
                    continue;
                }
            }
        }
        if let Op::Jz(v, t) | Op::Jnz(v, t) = x.clone() {
            let zero = matches!(x, Op::Jz(..));
            if t == i + 1 && mask & THREAD != 0 {
                removed[i] = true;
                any = true;
                continue;
            }
            if mask & FOLD != 0 && s.contains_key(&v) {
                let k = s[&v];
                if (zero && k == 0) || (!zero && k > 0) {
                    repl.insert(i, Op::Jmp(t));
                    any = true;
                    continue;
                }
                removed[i] = true;
                any = true;
                continue;
            }
            if mask & INVERT != 0 && i + 2 < n {
                if let Op::Jmp(z) = &prog.ins[i + 1] {
                    if t == i + 2 {
                        let nop = if zero {
                            Op::Jnz(v.clone(), *z)
                        } else {
                            Op::Jz(v.clone(), *z)
                        };
                        repl.insert(i, nop);
                        removed[i + 1] = true;
                        any = true;
                        continue;
                    }
                }
            }
            // clear/restore elimination
            if let Op::Jz(v, t) = x.clone() {
                if mask & CLEAR1 != 0 && i + 3 < n {
                    if let (Op::Dec(w), Op::Jmp(z)) = (&prog.ins[i + 1], &prog.ins[i + 2]) {
                        if *w == v && *z == i && t == i + 3 && !live_at(i + 3, &v) {
                            removed[i] = true;
                            removed[i + 1] = true;
                            removed[i + 2] = true;
                            any = true;
                            continue;
                        }
                    }
                }
                if mask & CLEAR2 != 0 && i + 3 < n {
                    if let (Op::Dec(w), Op::Inc(u)) = (&prog.ins[i + 1], &prog.ins[i + 2]) {
                        if let Op::Jmp(z) = &prog.ins[i + 3] {
                            if *w == v
                                && *u != v
                                && *z == i
                                && t == i + 4
                                && !live_at(i + 4, &v)
                                && !live_at(i + 4, u)
                            {
                                removed[i] = true;
                                removed[i + 1] = true;
                                removed[i + 2] = true;
                                removed[i + 3] = true;
                                any = true;
                                continue;
                            }
                        }
                    }
                }
            }
        }
        if mask & DEC0 != 0 {
            if let Op::Dec(v) = x.clone() {
                if s.get(&v) == Some(&0) {
                    removed[i] = true;
                    any = true;
                    continue;
                }
            }
        }
        if mask & DEAD != 0 {
            if let Op::Inc(v) | Op::Dec(v) | Op::Add(v, _) = x {
                if !out_live.contains(&v) && !lv_out[i].contains_idx(lv_idx[v.as_str()]) {
                    removed[i] = true;
                    any = true;
                    continue;
                }
            }
        }
    }
    if !any {
        return (prog.clone(), false);
    }
    // re-index
    let mut map = vec![0usize; n + 1];
    let mut k = 0;
    for i in 0..n {
        map[i] = k;
        if !removed[i] {
            k += 1;
        }
    }
    map[n] = k;
    let mut nxt = vec![0usize; n + 1];
    nxt[n] = k;
    for i in (0..n).rev() {
        nxt[i] = if removed[i] { nxt[i + 1] } else { map[i] };
    }
    let fix = |t: usize| nxt[t.min(n)];
    let mut out = Vec::new();
    for i in 0..n {
        if removed[i] {
            continue;
        }
        let x = repl.get(&i).cloned().unwrap_or_else(|| prog.ins[i].clone());
        let x = match x {
            Op::Jmp(t) => Op::Jmp(fix(t)),
            Op::Jz(v, t) => Op::Jz(v, fix(t)),
            Op::Jnz(v, t) => Op::Jnz(v, fix(t)),
            Op::JPin(p, t) => Op::JPin(p, fix(t)),
            Op::JnPin(p, t) => Op::JnPin(p, fix(t)),
            Op::Jgtv { x, t, p } => Op::Jgtv { x, t: fix(t), p },
            Op::Jltv { x, t, p } => Op::Jltv { x, t: fix(t), p },
            other => other,
        };
        out.push(x);
    }
    (
        Program {
            order: prog.order.clone(),
            ins: out,
            ports: prog.ports.clone(),
            cregs: prog.cregs.clone(),
            init: prog.init.clone(),
            src_name: prog.src_name.clone(),
            keep_vars: prog.keep_vars.clone(),
            bundles: vec![],
            machine: None,
            lanes: prog.lanes,
            mode_fast: prog.mode_fast,
            layout: None,
        },
        true,
    )
}

/// The default output-live set (outputs, displays, screens, kept vars).
pub fn default_out_live(prog: &Program) -> HashSet<String> {
    let mut s = HashSet::new();
    for o in &prog.ports.outs {
        s.insert(o.v.clone());
    }
    for (nm, nn) in &prog.ports.disp {
        for i in 0..*nn {
            for k in 0..10 {
                s.insert(format!("{}_d{}_{}", nm, i, k));
            }
        }
    }
    for sc in &prog.ports.screens {
        for y in 0..sc.h {
            for x in 0..sc.w {
                s.insert(format!("{}_{}_{}", sc.name, x, y));
            }
        }
    }
    s
}
