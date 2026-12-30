//! Bitvector circuits over a `Cnf` (for the bounded-equivalence miter).

use crate::sat::Cnf;

#[derive(Clone)]
pub struct BitVec {
    pub bits: Vec<i32>,
}

impl BitVec {
    pub fn constant(cnf: &mut Cnf, v: i64, w: usize) -> BitVec {
        let bits: Vec<i32> = (0..w).map(|i| cnf.gate((v >> i) & 1 == 1)).collect();
        BitVec { bits }
    }
    pub fn input(cnf: &mut Cnf, w: usize) -> BitVec {
        let bits: Vec<i32> = (0..w).map(|_| cnf.new_var()).collect();
        BitVec { bits }
    }
    pub fn mux(cnf: &mut Cnf, c: i32, a: &BitVec, b: &BitVec) -> BitVec {
        // out = c ? a : b
        let bits: Vec<i32> = a
            .bits
            .iter()
            .zip(b.bits.iter())
            .map(|(&x, &y)| {
                let o = cnf.new_var();
                // o = (c & x) | (!c & y)
                cnf.add(&[-o, c, -x]);
                cnf.add(&[-o, -c, -y]);
                cnf.add(&[o, -c, x]);
                cnf.add(&[o, c, y]);
                o
            })
            .collect();
        BitVec { bits }
    }
    pub fn eq(cnf: &mut Cnf, a: &BitVec, b: &BitVec) -> i32 {
        // o ↔ (a == b): true when every bit pair agrees, false otherwise.
        let n = a.bits.len().min(b.bits.len());
        let o = cnf.new_var();
        for i in 0..n {
            let x = a.bits[i];
            let y = b.bits[i];
            let d = cnf.xor(x, y); // differs at bit i
            cnf.add(&[-o, -d]); // o → no bit differs
        }
        // if every bit matches, o must hold
        let mut all_match = cnf.gate(true);
        for i in 0..n {
            let x = a.bits[i];
            let y = b.bits[i];
            let same = cnf.eq(x, y);
            all_match = cnf.and(all_match, same);
        }
        cnf.add(&[-all_match, o]);
        o
    }
    pub fn add_const(cnf: &mut Cnf, a: &BitVec, k: i64) -> BitVec {
        let w = a.bits.len();
        let kb = BitVec::constant(cnf, k, w);
        Self::add(cnf, a, &kb)
    }
    pub fn add(cnf: &mut Cnf, a: &BitVec, b: &BitVec) -> BitVec {
        let w = a.bits.len().min(b.bits.len());
        let mut carry = cnf.gate(false);
        let mut out = vec![];
        for i in 0..w {
            let x = a.bits[i];
            let y = b.bits[i];
            let t0 = cnf.xor(x, y);
            let s = cnf.xor(t0, carry);
            let c1 = cnf.and(x, y);
            let xy = cnf.xor(x, y);
            let c2 = cnf.and(xy, carry);
            carry = cnf.or(c1, c2);
            out.push(s);
        }
        BitVec { bits: out }
    }
    pub fn lt(cnf: &mut Cnf, a: &BitVec, b: &BitVec) -> i32 {
        Self::ult(cnf, a, b)
    }
    pub fn ult(cnf: &mut Cnf, a: &BitVec, b: &BitVec) -> i32 {
        let w = a.bits.len().min(b.bits.len());
        let mut lt = cnf.gate(false);
        for i in (0..w).rev() {
            let x = a.bits[i];
            let y = b.bits[i];
            // lt = (!x & y) | ((x <-> y) & lt)
            let nx = cnf.not(x);
            let a1 = cnf.and(nx, y);
            let a2 = cnf.eq(x, y);
            let a3 = cnf.and(a2, lt);
            let newlt = cnf.or(a1, a3);
            lt = newlt;
        }
        lt
    }
    pub fn gt(cnf: &mut Cnf, a: &BitVec, b: &BitVec) -> i32 {
        Self::ult(cnf, b, a)
    }
    pub fn ge(cnf: &mut Cnf, a: &BitVec, b: &BitVec) -> i32 {
        {
            let u = Self::ult(cnf, a, b);
            cnf.not(u)
        }
    }
    pub fn le(cnf: &mut Cnf, a: &BitVec, b: &BitVec) -> i32 {
        {
            let u = Self::ult(cnf, b, a);
            cnf.not(u)
        }
    }
    pub fn is_zero(cnf: &mut Cnf, a: &BitVec) -> i32 {
        let bits: Vec<i32> = a.bits.iter().map(|&x| cnf.not(x)).collect();
        cnf.some(&bits)
    }
    pub fn is_pos(cnf: &mut Cnf, a: &BitVec) -> i32 {
        {
            let z = Self::is_zero(cnf, a);
            cnf.not(z)
        }
    }
}
