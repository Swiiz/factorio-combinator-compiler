//! `rom_compress`: BDD/ZDD ROM compression for ROMs with more than 64
//! entries.
//!
//! A ROM decider emits *all* of its output rows whenever its guard DNF holds,
//! so two independent things can be compressed without changing behaviour:
//!
//! 1. **Rows.** Constant output rows that name the same signal are summed by
//!    the wire semantics (`sim::step` adds every emitted value into the net),
//!    so `[A]=2` and `[A]=3` can be folded into a single `[A]=5` row.
//! 2. **The guard.** The DNF is compiled into a reduced ordered BDD (one
//!    variable per distinct condition literal) and the minimised DNF is read
//!    back off the BDD's paths: any path to the 1 terminal is one cube, i.e.
//!    one OR-group of ANDed literals. This removes redundant literals and
//!    merges overlapping groups.
//!
//! Every rewrite is kept only when it strictly shrinks the row or condition
//! count of that combinator.

use crate::bdd;
use crate::ir::{CmpOp, Cond, Net, Operand, Program, Row, SigType};
use crate::pass::{Pass, PassCtx, VerboseMetric};
use crate::passes::{build_machine, machine_metrics};
use std::collections::{HashMap, HashSet};

pub struct RomCompressPass {
    pub threshold: usize,
    /// Maximum number of distinct guard literals fed to the BDD.
    pub max_vars: usize,
}

impl Default for RomCompressPass {
    fn default() -> Self {
        RomCompressPass {
            threshold: 64,
            max_vars: 16,
        }
    }
}

fn net_id(n: Option<Net>) -> Option<u8> {
    n.map(|n| match n {
        Net::Red => 0,
        Net::Green => 1,
        Net::Rom => 2,
    })
}

fn operand_key(o: &Operand) -> String {
    match o {
        Operand::Sig(s, n) => format!(
            "s:{}:{}:{}:{:?}",
            s.ty.as_str(),
            s.name,
            s.quality,
            net_id(Some(*n))
        ),
        Operand::Const(k) => format!("c:{}", k),
    }
}

fn cond_key(c: &Cond) -> String {
    format!(
        "{}:{}:{}",
        operand_key(&c.left),
        c.op.as_str(),
        operand_key(&c.right)
    )
}

fn negate(c: &Cond) -> Cond {
    let op = match c.op {
        CmpOp::Eq => CmpOp::Ne,
        CmpOp::Ne => CmpOp::Eq,
        CmpOp::Lt => CmpOp::Ge,
        CmpOp::Ge => CmpOp::Lt,
        CmpOp::Gt => CmpOp::Le,
        CmpOp::Le => CmpOp::Gt,
    };
    Cond {
        left: c.left.clone(),
        op,
        right: c.right.clone(),
        or: false,
    }
}

/// Split a flat `Cond` list into OR-groups of ANDed literals (the same
/// convention as `sim::eval_c`: a `Cond` with `or` starts a new group).
fn groups(conds: &[Cond]) -> Vec<Vec<&Cond>> {
    let mut gs = vec![];
    let mut start = 0usize;
    for i in 1..conds.len() {
        if conds[i].or {
            gs.push(conds[start..i].iter().collect());
            start = i;
        }
    }
    if start < conds.len() {
        gs.push(conds[start..].iter().collect());
    }
    gs
}

/// Minimise a DNF with a BDD over its distinct literals.
///
/// Returns `None` when the DNF cannot be represented (an empty guard list or
/// an empty OR-group, which means "always"), or when it would need more than
/// `max_vars` BDD variables.
fn minimize_dnf(conds: &[Cond], max_vars: usize) -> Option<Vec<Cond>> {
    let gs = groups(conds);
    if gs.is_empty() || gs.iter().any(|g| g.is_empty()) {
        return None;
    }
    // Intern every distinct literal as one BDD variable.
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut lits: Vec<Cond> = vec![];
    let mut groups_idx: Vec<Vec<usize>> = vec![];
    for g in &gs {
        let mut gi: Vec<usize> = vec![];
        for c in g {
            let key = cond_key(c);
            let next = index.len();
            let i = *index.entry(key).or_insert(next);
            if i == lits.len() {
                lits.push((*c).clone());
            }
            if !gi.contains(&i) {
                gi.push(i);
            }
        }
        groups_idx.push(gi);
    }
    if lits.len() > max_vars {
        return None;
    }
    // Truth table of the DNF over the literal variables.
    let mut onset: Vec<u64> = vec![];
    for a in 0u64..(1u64 << lits.len()) {
        if groups_idx
            .iter()
            .any(|g| g.iter().all(|&i| (a >> i) & 1 == 1))
        {
            onset.push(a);
        }
    }
    if onset.is_empty() {
        return None;
    }
    // Read the minimised DNF back: one cube per path to the 1 terminal.
    let (cubes, _size) = bdd::compress(&onset, lits.len());
    let mut out_groups: Vec<Vec<Cond>> = vec![];
    for c in &cubes {
        let mut grp: Vec<Cond> = vec![];
        for (i, l) in lits.iter().enumerate() {
            let bit = 1u64 << i;
            if c.ones & bit != 0 {
                grp.push(l.clone());
            } else if c.zeros & bit != 0 {
                grp.push(negate(l));
            }
        }
        // A cube containing both a literal and its negation is unsatisfiable.
        let keys: HashSet<String> = grp.iter().map(cond_key).collect();
        if grp.iter().any(|g| keys.contains(&cond_key(&negate(g)))) {
            continue;
        }
        // Drop duplicate literals while keeping the original order.
        let mut seen: HashSet<String> = HashSet::new();
        grp.retain(|g| seen.insert(cond_key(g)));
        if !grp.is_empty() {
            out_groups.push(grp);
        }
    }
    if out_groups.is_empty() {
        return None;
    }
    // Flatten, setting the `or` flag on the first literal of every group but
    // the first.
    let mut out: Vec<Cond> = vec![];
    for (gi, g) in out_groups.into_iter().enumerate() {
        for (li, mut c) in g.into_iter().enumerate() {
            c.or = gi > 0 && li == 0;
            out.push(c);
        }
    }
    Some(out)
}

impl Pass for RomCompressPass {
    fn name(&self) -> &'static str {
        "rom_compress"
    }
    fn tier(&self) -> u8 {
        4
    }
    fn run(&self, p: &mut Program, ctx: &mut PassCtx) {
        if p.bundles.is_empty() || p.ins.is_empty() {
            return;
        }
        let machine = match p.machine.clone() {
            Some(m) => m,
            None => match build_machine(p, ctx) {
                Ok(m) => {
                    p.machine = Some(m.clone());
                    m
                }
                Err(_) => return,
            },
        };
        let before = machine_metrics(&machine);
        let mut m2 = machine.clone();
        let mut rows_saved = 0usize;
        let mut conds_saved = 0usize;
        for ci in 0..m2.combs.len() {
            ctx.item(ci, m2.combs.len());
            if !m2.combs[ci].rom || m2.combs[ci].rows.len() <= self.threshold {
                continue;
            }
            // ---- rows: sum constant outputs per signal -------------------
            // Copy rows read a wire value and cannot be folded into a
            // constant, so a ROM that has any is left alone.
            if m2.combs[ci].rows.iter().all(|r| !r.copy && r.net.is_none()) {
                let n0 = m2.combs[ci].rows.len();
                let mut order: Vec<crate::ir::Signal> = vec![];
                let mut sums: HashMap<(SigType, String, String), i64> = HashMap::new();
                for r in &m2.combs[ci].rows {
                    let key = (r.sig.ty.clone(), r.sig.name.clone(), r.sig.quality.clone());
                    if !sums.contains_key(&key) {
                        order.push(r.sig.clone());
                    }
                    let s = sums.entry(key).or_insert(0);
                    *s = s.saturating_add(r.k);
                }
                let rows: Vec<Row> = order
                    .into_iter()
                    .filter_map(|sig| {
                        let key = (sig.ty.clone(), sig.name.clone(), sig.quality.clone());
                        let k = *sums.get(&key).unwrap_or(&0);
                        if k == 0 {
                            return None;
                        }
                        Some(Row {
                            sig,
                            net: None,
                            copy: false,
                            k,
                        })
                    })
                    .collect();
                if rows.len() < n0 {
                    rows_saved += n0 - rows.len();
                    m2.combs[ci].rows = rows;
                }
            }
            // ---- guard: BDD-minimised DNF ---------------------------------
            if let Some(nc) = minimize_dnf(&m2.combs[ci].conds, self.max_vars) {
                if nc.len() < m2.combs[ci].conds.len() {
                    conds_saved += m2.combs[ci].conds.len() - nc.len();
                    m2.combs[ci].conds = nc;
                }
            }
        }
        let after = machine_metrics(&m2);
        if rows_saved > 0 || conds_saved > 0 {
            p.machine = Some(m2);
            if rows_saved > 0 {
                ctx.stats
                    .insert("rom_compress.rows".into(), rows_saved.to_string());
            }
            if conds_saved > 0 {
                ctx.stats
                    .insert("rom_compress.conds".into(), conds_saved.to_string());
            }
        } else {
            p.machine = Some(machine);
        }
        if ctx.verbose {
            ctx.verbose_event(
                "rom_compress",
                ctx.step,
                &format!(
                    "ROM compression: {} row{} and {} condition{} folded",
                    rows_saved,
                    if rows_saved == 1 { "" } else { "s" },
                    conds_saved,
                    if conds_saved == 1 { "" } else { "s" }
                ),
                vec![
                    VerboseMetric {
                        label: "rows folded".into(),
                        value: rows_saved.to_string(),
                        highlight: rows_saved > 0,
                    },
                    VerboseMetric {
                        label: "conditions folded".into(),
                        value: conds_saved.to_string(),
                        highlight: conds_saved > 0,
                    },
                    VerboseMetric {
                        label: "conditions before".into(),
                        value: before.conds.to_string(),
                        highlight: false,
                    },
                    VerboseMetric {
                        label: "conditions after".into(),
                        value: after.conds.to_string(),
                        highlight: after.conds < before.conds,
                    },
                ],
                0,
            );
        }
    }
}
