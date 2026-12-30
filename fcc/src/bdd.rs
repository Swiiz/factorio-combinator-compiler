//! Reduced ordered binary decision diagrams for ROM compression.
//!
//! A ROM entry is a (guard ∧ output) pair. For ROMs with more than 64 entries
//! the truth table is compiled into a ROBDD and the ROM rows are rebuilt from
//! the BDD's paths, which merges rows whose guards share structure.

use std::collections::HashMap;

/// A cube: (bits that must be 1, bits that must be 0). Unlisted bits are
/// don't-cares.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cube {
    pub ones: u64,
    pub zeros: u64,
}

impl Cube {
    pub fn covers(&self, m: u64) -> bool {
        (m & self.ones) == self.ones && (m & self.zeros) == 0
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct BddNode {
    var: usize,
    low: u32,
    high: u32,
}

pub struct Bdd {
    nodes: Vec<BddNode>,
    unique: HashMap<(usize, u32, u32), u32>,
    /// index of the 0 terminal
    false_t: u32,
    /// index of the 1 terminal
    true_t: u32,
    order: Vec<usize>,
}

impl Bdd {
    pub fn new(nvars: usize) -> Bdd {
        let mut b = Bdd {
            nodes: vec![],
            unique: HashMap::new(),
            false_t: 0,
            true_t: 0,
            order: (0..nvars).collect(),
        };
        b.false_t = 0;
        b.true_t = 1;
        b
    }
    fn node(&mut self, var: usize, low: u32, high: u32) -> u32 {
        if low == high {
            return low;
        }
        if let Some(&i) = self.unique.get(&(var, low, high)) {
            return i;
        }
        let i = self.nodes.len() as u32 + 2;
        self.nodes.push(BddNode { var, low, high });
        self.unique.insert((var, low, high), i);
        i
    }
    fn eval(&mut self, cube: u64) -> u32 {
        // Build the cube's indicator: for each variable k the branch on
        // (cube >> k) & 1 selects the 1-terminal and the other branch the
        // 0-terminal. Variables are wrapped from the top down so that
        // variable 0 ends up at the root.
        let n = self.order.len();
        // terminal chain: the bottom of the cube
        let mut f = self.true_t;
        for k in (0..n).rev() {
            let bit = (cube >> k) & 1 == 1;
            let (low, high) = if bit {
                (self.false_t, f)
            } else {
                (f, self.false_t)
            };
            f = self.node(k, low, high);
        }
        f
    }
    /// Build the BDD of the OR of the given onset cubes.
    pub fn build(&mut self, onset: &[u64]) -> u32 {
        let mut f = self.false_t;
        for &c in onset {
            let g = self.eval(c);
            f = self.or(f, g);
        }
        f
    }
    /// Structural sharing apply (OR) over the variable order.
    pub fn or(&mut self, f1: u32, f2: u32) -> u32 {
        if f1 == self.false_t {
            return f2;
        }
        if f2 == self.false_t {
            return f1;
        }
        if f1 == self.true_t || f2 == self.true_t {
            return self.true_t;
        }
        if f1 == f2 {
            return f1;
        }
        let n1 = self.nodes[(f1 - 2) as usize];
        let n2 = self.nodes[(f2 - 2) as usize];
        let v = n1.var.min(n2.var);
        let (l1, h1) = if n1.var == v {
            (n1.low, n1.high)
        } else {
            (f1, f1)
        };
        let (l2, h2) = if n2.var == v {
            (n2.low, n2.high)
        } else {
            (f2, f2)
        };
        let low = self.or(l1, l2);
        let high = self.or(h1, h2);
        self.node(v, low, high)
    }

    /// Rebuild the DNF rows from the BDD: one cube per path to the 1 terminal.
    /// Variables the BDD reduced away become don't-cares in the cube.
    pub fn cubes(&self, f: u32, nvars: usize) -> Vec<Cube> {
        let mut out = vec![];
        self.paths(f, 0, 0, nvars, &mut out);
        out
    }
    fn paths(&self, f: u32, ones: u64, zeros: u64, nvars: usize, out: &mut Vec<Cube>) {
        if f == self.true_t {
            // every variable not decided on the path is a don't-care
            out.push(Cube { ones, zeros });
            return;
        }
        if f == self.false_t {
            return;
        }
        let n = self.nodes[(f - 2) as usize];
        // the variables skipped between this node and the root are don't-cares
        let _ = nvars;
        self.paths(n.low, ones, zeros | (1 << n.var), nvars, out);
        self.paths(n.high, ones | (1 << n.var), zeros, nvars, out);
    }

    pub fn size(&self) -> usize {
        self.nodes.len()
    }
}

/// Compress a truth table (onset cubes) and return the rebuilt cubes.
pub fn compress(onset: &[u64], nvars: usize) -> (Vec<Cube>, usize) {
    let mut b = Bdd::new(nvars);
    let f = b.build(onset);
    let cubes = b.cubes(f, nvars);
    (cubes, b.size())
}
