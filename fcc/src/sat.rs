//! SAT: `varisat` wrapper used for equivalence obligations (peephole pairs),
//! arm mutual-exclusion checks and the pipeline-conformance miter.

use varisat::{ExtendFormula, Lit, Solver, Var};

/// A tiny CNF builder.
pub struct Cnf {
    pub clauses: Vec<Vec<i32>>,
    pub n_vars: usize,
}

impl Default for Cnf {
    fn default() -> Self {
        Self::new()
    }
}

impl Cnf {
    pub fn new() -> Cnf {
        Cnf {
            clauses: vec![],
            n_vars: 0,
        }
    }
    pub fn new_var(&mut self) -> i32 {
        self.n_vars += 1;
        self.n_vars as i32
    }
    pub fn add(&mut self, lits: &[i32]) {
        self.clauses.push(lits.to_vec());
    }
    pub fn and(&mut self, a: i32, b: i32) -> i32 {
        let o = self.new_var();
        self.add(&[-o, a]);
        self.add(&[-o, b]);
        self.add(&[o, -a, -b]);
        o
    }
    pub fn or(&mut self, a: i32, b: i32) -> i32 {
        let o = self.new_var();
        self.add(&[o, -a]);
        self.add(&[o, -b]);
        self.add(&[-o, a, b]);
        o
    }
    pub fn not(&mut self, a: i32) -> i32 {
        let o = self.new_var();
        self.add(&[-o, -a]);
        self.add(&[o, a]);
        o
    }
    pub fn eq(&mut self, a: i32, b: i32) -> i32 {
        let o = self.new_var();
        self.add(&[-o, -a, b]);
        self.add(&[-o, a, -b]);
        self.add(&[o, -a, -b]);
        self.add(&[o, a, b]);
        o
    }
    /// Constant gate: 1 = true, 2 = false.
    pub fn gate(&mut self, c: bool) -> i32 {
        let v = self.new_var();
        self.add(&[if c { v } else { -v }]);
        v
    }
    /// XOR of two literals.
    pub fn xor(&mut self, a: i32, b: i32) -> i32 {
        let o = self.new_var();
        self.add(&[-o, a, b]);
        self.add(&[-o, -a, -b]);
        self.add(&[o, -a, b]);
        self.add(&[o, a, -b]);
        o
    }
    /// "at least one of lits" (OR).
    pub fn some(&mut self, lits: &[i32]) -> i32 {
        let mut acc = self.gate(false);
        for &l in lits {
            acc = self.or(acc, l);
        }
        acc
    }
}

pub enum SatResult {
    Sat,
    Unsat,
}

/// Solve a CNF (with `assume` forced true).
fn to_lit(l: i32) -> Lit {
    let v = Var::from_dimacs((l.abs() as isize).max(1));
    if l > 0 {
        Lit::from(v)
    } else {
        !Lit::from(v)
    }
}

pub fn solve(cnf: &Cnf, assume: &[i32]) -> SatResult {
    let mut solver = Solver::new();
    for cl in &cnf.clauses {
        let ls: Vec<Lit> = cl.iter().map(|&l| to_lit(l)).collect();
        solver.add_clause(&ls);
    }
    for &a in assume {
        solver.add_clause(&[to_lit(a)]);
    }
    match solver.solve() {
        Ok(true) => SatResult::Sat,
        _ => SatResult::Unsat,
    }
}

/// Is the miter satisfiable when the difference is forced, i.e. do the two
/// circuits differ? `diff` is the literal that is true exactly when they do.
pub fn miter_equivalent(cnf: &Cnf, diff: i32) -> bool {
    matches!(solve(cnf, &[diff]), SatResult::Unsat)
}

/// Implication check: `a => b` holds iff ¬a ∧ b is UNSAT.
/// Implication check: `a => b` holds iff a ∧ ¬b is UNSAT (no counterexample).
pub fn implies(cnf: &Cnf, a: i32, b: i32) -> bool {
    matches!(solve(cnf, &[a, -b]), SatResult::Unsat)
}

pub fn _unused(_v: Var) {}
