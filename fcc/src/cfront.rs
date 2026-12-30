//! C frontend: C-subset source -> assembly text.
//!
//! Non-negative integers with saturating subtraction. Functions are inlined at
//! each call site (no stack, no recursion). `tick { ... }` blocks compile to
//! one synchronous machine tick. Everything constant inside them is folded by
//! the compiler.
//!
//! This is a faithful port of the reference `ccomp`.

use crate::asm::ParseError;
use std::collections::HashMap;

pub mod tick;

type R<T> = Result<T, ParseError>;

fn er<T>(f: &str, ln: usize, msg: &str) -> R<T> {
    Err(ParseError(format!("{} line {}: {}", f, ln, msg)))
}

// ------------------------------------------------------------- expressions --

#[derive(Clone, Debug)]
pub(crate) enum Expr {
    Num(i64),
    Var(String),
    Rd(String),
    Chg(String),
    In(String),
    Un(Box<Expr>),
    Bin(String, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

#[derive(Clone)]
pub(crate) struct Tok {
    v: String,
    ln: usize,
    f: String,
}

fn prec(op: &str) -> Option<u32> {
    Some(match op {
        "||" => 1,
        "&&" => 2,
        "==" | "!=" => 3,
        "<" | ">" | "<=" | ">=" => 4,
        "+" | "-" => 5,
        "*" | "/" | "%" => 6,
        _ => return None,
    })
}

fn fold(op: &str, a: i64, b: i64) -> i64 {
    match op {
        "+" => a + b,
        "-" => (a - b).max(0),
        "*" => a * b,
        "/" => a.checked_div(b).unwrap_or(0),
        "%" => a.checked_rem(b).unwrap_or(0),
        _ => 0,
    }
}

// ---------------------------------------------------------------- compiler --

pub(crate) struct Cfn {
    pub(crate) ps: Vec<String>,
    pub(crate) body: Vec<Tok>,
    pub(crate) safe: HashMap<String, bool>,
}

pub(crate) struct Cc {
    pub(crate) defs: HashMap<String, String>,
    pub(crate) hdr: Vec<String>,
    pub(crate) gen: Vec<String>,
    pub(crate) share_in: bool,
    pub(crate) a: Vec<String>,
    pub(crate) t: Vec<Tok>,
    pub(crate) p: usize,
    pub(crate) sc: Vec<HashMap<String, String>>,
    pub(crate) fns: HashMap<String, Cfn>,
    pub(crate) depth: usize,
    pub(crate) cur: String,
    pub(crate) brk: Vec<(String, String)>,
    pub(crate) lc: usize,
    pub(crate) tc: usize,
    pub(crate) free: Vec<String>,
    pub(crate) held: Vec<String>,
    pub(crate) ret: Option<(String, String)>,
    pub(crate) used: std::collections::HashSet<String>,
    pub(crate) kc: std::collections::HashSet<String>,
    pub(crate) fold_cap: i64,
    pub(crate) tick_env: Vec<HashMap<String, tick::EnvVal>>,
    pub(crate) tick_wire_id: usize,
    pub(crate) tick_cdepth: usize,
}

impl Cc {
    pub(crate) fn new(fold_cap: i64) -> Cc {
        Cc {
            defs: HashMap::new(),
            hdr: vec![],
            gen: vec![],
            share_in: false,
            a: vec![],
            t: vec![],
            p: 0,
            sc: vec![HashMap::new()],
            fns: HashMap::new(),
            depth: 0,
            cur: String::new(),
            brk: vec![],
            lc: 0,
            tc: 0,
            free: vec![],
            held: vec![],
            ret: None,
            used: std::collections::HashSet::new(),
            kc: std::collections::HashSet::new(),
            fold_cap,
            tick_env: vec![HashMap::new()],
            tick_wire_id: 0,
            tick_cdepth: 0,
        }
    }

    /// Constant folding of pure calls: when every argument is a number and the
    /// function can touch nothing but its own locals, generate the fragment
    /// and run it on a tiny interpreter; keep the result and throw the code
    /// away.
    fn try_fold(&mut self, f: &str, args: &[Val]) -> R<Option<i64>> {
        if !args.iter().all(|a| matches!(a, Val::Num(_))) {
            return Ok(None);
        }
        if !self.pure_fn(f, &mut std::collections::HashSet::new()) {
            return Ok(None);
        }
        let mark = self.a.len();
        let mh = self.hdr.len();
        let r = self.callv(f, args)?;
        let consts: Vec<String> = self
            .hdr
            .iter()
            .filter(|l| l.starts_with(".var "))
            .cloned()
            .collect();
        let frag = format!("{}\n{}", consts.join("\n"), self.a[mark..].join("\n"));
        match eval_fragment(&frag, &r) {
            Some(v) if v <= self.fold_cap => {
                // the constant is cheap to load: keep it, drop the code
                self.a.truncate(mark);
                self.hdr.truncate(mh);
                self.held.pop();
                self.free.push(r);
                Ok(Some(v))
            }
            // keep the code when the constant is too costly to load
            _ => Ok(None),
        }
    }

    /// A function is pure when it can touch nothing but its own locals: no
    /// ports, no display, no wait/halt, no globals, and every call it makes is
    /// itself pure.
    fn pure_fn(&self, f: &str, stack: &mut std::collections::HashSet<String>) -> bool {
        let (ps, body) = match self.fns.get(f) {
            Some(x) => (x.ps.clone(), x.body.clone()),
            None => return false,
        };
        if f == "main" || f == "wait" || stack.contains(f) {
            return false;
        }
        stack.insert(f.to_string());
        let mut locals: std::collections::HashSet<String> = ps.iter().cloned().collect();
        for (i, t) in body.iter().enumerate() {
            if t.v != "int" {
                continue;
            }
            if let Some(n) = body.get(i + 1) {
                locals.insert(n.v.clone());
            }
            for j in i + 2..body.len() {
                let w = &body[j].v;
                if w == "," {
                    if let Some(n) = body.get(j + 1) {
                        locals.insert(n.v.clone());
                    }
                } else if w == ";" {
                    break;
                }
            }
        }
        let mut pure = true;
        for i in 0..body.len() {
            if !pure {
                break;
            }
            let v = &body[i].v;
            if matches!(
                v.as_str(),
                "in" | "read" | "changed" | "show" | "wait" | "halt"
            ) {
                pure = false;
                break;
            }
            if !v
                .chars()
                .next()
                .map(|c| c.is_ascii_alphabetic() || c == '_')
                .unwrap_or(false)
            {
                continue;
            }
            if matches!(
                v.as_str(),
                "if" | "while"
                    | "for"
                    | "do"
                    | "else"
                    | "return"
                    | "break"
                    | "continue"
                    | "int"
                    | "void"
            ) {
                continue;
            }
            if body.get(i + 1).map(|x| x.v == "(").unwrap_or(false) && self.fns.contains_key(v) {
                pure = self.pure_fn(v, stack);
                continue;
            }
            if !locals.contains(v) && !self.fns.contains_key(v) && !is_kconst(v) {
                pure = false;
            }
        }
        stack.remove(f);
        pure
    }
}

impl Cc {
    fn er<T>(&self, msg: &str) -> R<T> {
        let t = self
            .t
            .get(self.p.min(self.t.len().saturating_sub(1)))
            .cloned()
            .unwrap_or(Tok {
                v: String::new(),
                ln: 0,
                f: "stdlib".into(),
            });
        er(&t.f, t.ln, msg)
    }
    fn pk(&self) -> Option<&str> {
        self.t.get(self.p).map(|x| x.v.as_str())
    }
    fn nx(&mut self) -> Option<String> {
        let v = self.t.get(self.p).map(|x| x.v.clone());
        if v.is_some() {
            self.p += 1;
        }
        v
    }
    fn is(&mut self, v: &str) -> bool {
        if self.pk() == Some(v) {
            self.p += 1;
            true
        } else {
            false
        }
    }
    fn ex(&mut self, v: &str) -> R<()> {
        if !self.is(v) {
            return self.er(&format!(
                "expected {}, got {}",
                v,
                self.pk().unwrap_or("end of file")
            ));
        }
        Ok(())
    }
    fn e(&mut self, s: String) {
        self.a.push(s);
    }
    fn l(&mut self) -> String {
        let l = format!("L{}", self.lc);
        self.lc += 1;
        l
    }
    fn lab(&mut self, l: &str) {
        self.e(format!("{}:", l));
    }
    fn kc_const(&mut self, n: i64) -> String {
        let k = format!("_k{}", n);
        if self.kc.insert(k.clone()) {
            self.hdr.push(format!(".var {} = {}", k, n));
        }
        k
    }
    fn clr(&mut self, x: &str) {
        let (a, b) = (self.l(), self.l());
        self.lab(&a);
        self.e(format!("jz {},{}", x, b));
        self.e(format!("dec {}", x));
        self.e(format!("jmp {}", a));
        self.lab(&b);
    }
    fn tmp(&mut self) -> String {
        let v = match self.free.pop() {
            Some(v) => v,
            None => {
                let v = format!("_t{}", self.tc);
                self.tc += 1;
                v
            }
        };
        self.held.push(v.clone());
        self.clr(&v);
        v
    }
    fn inc(&mut self, x: &str, c: i64) {
        for _ in 0..c {
            self.e(format!("inc {}", x));
        }
    }
    fn dec(&mut self, x: &str, c: i64) {
        for _ in 0..c {
            self.e(format!("dec {}", x));
        }
    }
    /// mv d, s: d += s (or d -= s with op="dec"), s is preserved.
    fn mv(&mut self, d: &str, s: &str, op: &str) {
        let t = self.tmp();
        let (a, b, f) = (self.l(), self.l(), self.l());
        self.lab(&a);
        self.e(format!("jz {},{}", s, b));
        self.e(format!("dec {}", s));
        self.e(format!("{} {}", op, d));
        self.e(format!("inc {}", t));
        self.e(format!("jmp {}", a));
        self.lab(&b);
        self.e(format!("jz {},{}", t, f));
        self.e(format!("dec {}", t));
        self.e(format!("inc {}", s));
        self.e(format!("jmp {}", b));
        self.lab(&f);
        self.release_to(self.held.len() - 1);
    }
    fn setv(&mut self, x: &str, o: Val) {
        if let Val::Reg(r) = &o {
            if r == x {
                return;
            }
        }
        self.clr(x);
        match o {
            Val::Num(n) => self.inc(x, n),
            Val::Reg(r) => {
                self.mv(x, &r, "inc");
            }
        }
    }
    fn release_to(&mut self, m: usize) {
        while self.held.len() > m {
            if let Some(v) = self.held.pop() {
                self.free.push(v);
            }
        }
    }
    fn rel(&mut self, m: usize) {
        self.release_to(m);
    }
    fn nm_is_main(&self) -> bool {
        self.depth == 0 || self.cur == "main"
    }
    fn uq(&mut self, n: &str) -> String {
        let mut v = n.to_string();
        let mut i = 1;
        while self.used.contains(&v) || v.starts_with("_t") {
            v = format!("{}_{}", n, i);
            i += 1;
        }
        self.used.insert(v.clone());
        v
    }
    fn decl(&mut self, n: &str) -> String {
        let v = if self.nm_is_main() {
            self.uq(n)
        } else {
            self.tmp()
        };
        self.sc.last_mut().unwrap().insert(n.to_string(), v.clone());
        v
    }
    fn look(&self, n: &str) -> R<String> {
        for i in (0..self.sc.len()).rev() {
            if let Some(v) = self.sc[i].get(n) {
                return Ok(v.clone());
            }
        }
        self.er(&format!("undeclared {}", n))
    }

    // ------------------------------------------------------------ parsing --
    fn expr(&mut self, mp: u32) -> R<Expr> {
        let mut a = self.un()?;
        loop {
            let o = self.pk().unwrap_or("").to_string();
            let r = match prec(&o) {
                Some(r) => r,
                None => return Ok(a),
            };
            if r < mp {
                return Ok(a);
            }
            self.p += 1;
            let b = self.expr(r + 1)?;
            a = Expr::Bin(o, Box::new(a), Box::new(b));
        }
    }
    fn un(&mut self) -> R<Expr> {
        if self.is("!") {
            return Ok(Expr::Un(Box::new(self.un()?)));
        }
        if self.is("(") {
            let a = self.expr(1)?;
            self.ex(")")?;
            return Ok(a);
        }
        let v = self
            .nx()
            .ok_or_else(|| ParseError("unexpected end".into()))?;
        if v.chars().all(|c| c.is_ascii_digit()) {
            return Ok(Expr::Num(v.parse().unwrap()));
        }
        if v == "read" {
            self.ex("(")?;
            let n = self.nx().unwrap_or_default();
            self.ex(")")?;
            return Ok(Expr::Rd(n));
        }
        if v == "changed" {
            self.ex("(")?;
            let n = self.nx().unwrap_or_default();
            self.ex(")")?;
            return Ok(Expr::Chg(n));
        }
        if v == "in" {
            self.ex("(")?;
            let n = self.nx().unwrap_or_default();
            self.ex(")")?;
            return Ok(Expr::In(n));
        }
        if v == "plot" {
            self.ex("(")?;
            let nm = self.nx().unwrap_or_default();
            self.ex(",")?;
            let a = self.expr(1)?;
            self.ex(",")?;
            let b = self.expr(1)?;
            self.ex(",")?;
            let c = self.expr(1)?;
            self.ex(")")?;
            if !self.fns.contains_key(&format!("plot_{}", nm)) {
                return self.er(&format!("no #screen named {}", nm));
            }
            return Ok(Expr::Call(format!("plot_{}", nm), vec![a, b, c]));
        }
        if v == "show" {
            self.ex("(")?;
            let nm = self.nx().unwrap_or_default();
            self.ex(",")?;
            let a = self.expr(1)?;
            self.ex(")")?;
            if !self.fns.contains_key(&format!("show_{}", nm)) {
                return self.er(&format!("no #display named {}", nm));
            }
            return Ok(Expr::Call(format!("show_{}", nm), vec![a]));
        }
        if self.pk() == Some("(") {
            self.p += 1;
            let mut a = vec![];
            while !self.is(")") {
                a.push(self.expr(1)?);
                self.is(",");
            }
            return Ok(Expr::Call(v, a));
        }
        if self.hdr.iter().any(|h| {
            let w: Vec<&str> = h.split(' ').collect();
            w.len() > 1 && w[0] == ".in" && w[1] == v
        }) {
            return Ok(Expr::Rd(v));
        }
        Ok(Expr::Var(v))
    }
    fn is_c(&self, n: &Expr) -> bool {
        matches!(n, Expr::In(_) | Expr::Un(_))
            || matches!(n, Expr::Bin(o, _, _) if matches!(o.as_str(), "||" | "&&" | "==" | "!=" | "<" | ">" | "<=" | ">="))
    }

    /// Evaluate an expression to code: either a compile-time constant or a
    /// register holding the value.
    fn val(&mut self, n: &Expr) -> R<Val> {
        match n {
            Expr::Num(v) => Ok(Val::Num(*v)),
            Expr::Var(v) => {
                let r = self.look(v)?;
                Ok(Val::Reg(r))
            }
            Expr::Call(f, args) => {
                let mut vs = vec![];
                for a in args {
                    vs.push(self.val(a)?);
                }
                if let Some(fv) = self.try_fold(f, &vs)? {
                    return Ok(Val::Num(fv));
                }
                let r = self.callv(f, &vs)?;
                Ok(Val::Reg(r))
            }
            Expr::Rd(port) => {
                if self.share_in {
                    self.e(format!("ld _in_,{}", port));
                    let t = self.tmp();
                    self.mv(&t, "_in_", "inc");
                    return Ok(Val::Reg(t));
                }
                let r = format!("_in_{}", port);
                self.e(format!("ld {},{}", r, port));
                Ok(Val::Reg(r))
            }
            Expr::Chg(port) => {
                let r = format!("_in_{}", port);
                let f = format!("{}_chg", r);
                let t = self.tmp();
                let (e1, c1) = (self.l(), self.l());
                self.e(format!("ld {},{}", r, port));
                self.e(format!("jz {},{}", f, e1));
                self.e(format!("inc {}", t));
                self.lab(&c1);
                self.e(format!("jz {},{}", f, e1));
                self.e(format!("dec {}", f));
                self.e(format!("jmp {}", c1));
                self.lab(&e1);
                Ok(Val::Reg(t))
            }
            Expr::In(_) => {
                let t = self.tmp();
                let (a, b) = (self.l(), self.l());
                self.br(n, &a, &b)?;
                self.lab(&a);
                self.e(format!("inc {}", t));
                self.lab(&b);
                Ok(Val::Reg(t))
            }
            Expr::Un(_) => {
                let t = self.tmp();
                let (a, b) = (self.l(), self.l());
                self.br(n, &a, &b)?;
                self.lab(&a);
                self.e(format!("inc {}", t));
                self.lab(&b);
                Ok(Val::Reg(t))
            }
            Expr::Bin(o, x, y) => {
                // logical/comparison operators produce a 0/1 flag, which needs
                // the branch machinery rather than arithmetic
                if self.is_c(n) {
                    let t = self.tmp();
                    let (a, b) = (self.l(), self.l());
                    self.br(n, &a, &b)?;
                    self.lab(&a);
                    self.e(format!("inc {}", t.clone()));
                    self.lab(&b);
                    return Ok(Val::Reg(t));
                }
                let a = self.val(x)?;
                let b = self.val(y)?;
                let na = a.is_num();
                let nb = b.is_num();
                if na && nb {
                    let fv = fold(o, a.num(), b.num());
                    if fv <= self.fold_cap {
                        return Ok(Val::Num(fv));
                    }
                }
                if o == "+" {
                    if na && a.num() == 0 {
                        return Ok(b);
                    }
                    if nb && b.num() == 0 {
                        return Ok(a);
                    }
                }
                if o == "-" {
                    if nb && b.num() == 0 {
                        return Ok(a);
                    }
                    if na && a.num() == 0 {
                        return Ok(Val::Num(0));
                    }
                }
                if o == "*" {
                    if (na && a.num() == 0) || (nb && b.num() == 0) {
                        return Ok(Val::Num(0));
                    }
                    if na && a.num() == 1 {
                        return Ok(b);
                    }
                    if nb && b.num() == 1 {
                        return Ok(a);
                    }
                }
                if o == "/" {
                    if nb && b.num() == 1 {
                        return Ok(a);
                    }
                    if na && a.num() == 0 {
                        return Ok(Val::Num(0));
                    }
                }
                if o == "%" {
                    if nb && b.num() == 1 {
                        return Ok(Val::Num(0));
                    }
                    if na && a.num() == 0 {
                        return Ok(Val::Num(0));
                    }
                }
                if o == "&&" && nb && b.num() == 0 {
                    return Ok(Val::Num(0));
                }
                if o == "+" || o == "-" {
                    let t = self.tmp();
                    let plus = o == "+";
                    match a {
                        Val::Num(k) => self.inc(&t, k),
                        Val::Reg(r) => {
                            self.mv(&t, &r, "inc");
                        }
                    }
                    match b {
                        Val::Num(k) => {
                            if plus {
                                self.inc(&t, k)
                            } else {
                                self.dec(&t, k)
                            }
                        }
                        Val::Reg(r) => {
                            let op = if plus { "inc" } else { "dec" };
                            self.mv(&t, &r, op);
                        }
                    }
                    return Ok(Val::Reg(t));
                }
                let f = match o.as_str() {
                    "*" => "mul",
                    "/" => "div",
                    "%" => "mod",
                    _ => unreachable!(),
                };
                let r = self.callv(f, &[a, b])?;
                Ok(Val::Reg(r))
            }
        }
    }

    /// Branch on a condition: execute t when true, f when false.
    fn br(&mut self, n: &Expr, t: &str, f: &str) -> R<()> {
        match n {
            Expr::Bin(o, x, y) if matches!(o.as_str(), "<" | ">" | "<=" | ">=" | "==" | "!=")
                && matches!((&**x, &**y), (Expr::In(_), Expr::Num(2..)) | (Expr::Num(2..), Expr::In(_))) =>
            {
                Err(crate::asm::ParseError("in(port) is only 0 or 1. To compare the value, use the port name inside tick { }".into()))
            }
            Expr::Un(x) => self.br(x, f, t),
            Expr::In(p) => {
                self.e(format!("jpin {},{}", p, t));
                self.e(format!("jmp {}", f));
                Ok(())
            }
            Expr::Bin(o, x, y) if (o == "&&" || o == "||") => {
                let m = self.l();
                let and = o == "&&";
                self.br(x, if and { &m } else { t }, if and { f } else { &m })?;
                self.lab(&m);
                self.br(y, t, f)
            }
            Expr::Bin(o, x, y) if prec(o) == Some(4) && matches!(**x, Expr::Rd(_)) && matches!(**y, Expr::Rd(_)) => {
                let a = if let Expr::Rd(a) = &**x { a.clone() } else { unreachable!() };
                let bn = if let Expr::Rd(b) = &**y { b.clone() } else { unreachable!() };
                match o.as_str() {
                    "<" => {
                        self.e(format!("jltv {},{},{}", bn, t, a));
                        self.e(format!("jmp {}", f));
                    }
                    ">" => {
                        self.e(format!("jgtv {},{},{}", bn, t, a));
                        self.e(format!("jmp {}", f));
                    }
                    "<=" => {
                        self.e(format!("jgtv {},{},{}", bn, f, a));
                        self.e(format!("jmp {}", t));
                    }
                    ">=" => {
                        self.e(format!("jltv {},{},{}", bn, f, a));
                        self.e(format!("jmp {}", t));
                    }
                    _ => {
                        let v = self.val(n)?;
                        match v {
                            Val::Num(k) => self.e(format!("jmp {}", if k != 0 { t } else { f })),
                            Val::Reg(r) => {
                                self.e(format!("jz {},{}", r, f));
                                self.e(format!("jmp {}", t));
                            }
                        }
                    }
                }
                Ok(())
            }
            Expr::Bin(o, x, y) if prec(o) == Some(4) => {
                let mut pa = x.clone();
                let mut pb = y.clone();
                let mut oo = o.clone();
                if let (Expr::Num(_), Expr::Rd(_)) = (&*pa, &*pb) {
                    std::mem::swap(&mut pa, &mut pb);
                    oo = match oo.as_str() {
                        "<" => ">".into(),
                        ">" => "<".into(),
                        "<=" => ">=".into(),
                        ">=" => "<=".into(),
                        _ => oo.clone(),
                    };
                }
                if let (Expr::Rd(a), Expr::Num(b)) = (&*pa, &*pb) {
                    let lt = oo == "<" || oo == "<=";
                    let k = match oo.as_str() {
                        "<" => *b,
                        "<=" => b + 1,
                        ">" => *b,
                        ">=" => b - 1,
                        _ => unreachable!(),
                    };
                    if if lt { k <= 0 } else { k < 0 } {
                        self.e(format!("jmp {}", if lt { f } else { t }));
                        return Ok(());
                    }
                    if !lt && k == 0 {
                        self.e(format!("jpin {},{}", a, t));
                        self.e(format!("jmp {}", f));
                        return Ok(());
                    }
                    let kk = self.kc_const(k);
                    self.e(format!("{} {},{},{}", if lt { "jltv" } else { "jgtv" }, kk, t, a));
                    self.e(format!("jmp {}", f));
                    return Ok(());
                }
                self.br_general(n, t, f)
            }
            Expr::Bin(o, _, _) if prec(o) == Some(3) || prec(o) == Some(4) => self.br_general(n, t, f),
            _ => {
                let v = self.val(n)?;
                match v {
                    Val::Num(k) => self.e(format!("jmp {}", if k != 0 { t } else { f })),
                    Val::Reg(r) => {
                        self.e(format!("jnz {},{}", r, t));
                        self.e(format!("jmp {}", f));
                    }
                }
                Ok(())
            }
        }
    }
    /// General comparison of two runtime values. The reference compiles a
    /// string/string comparison as a simultaneous countdown of both operands
    /// (which halves the work of comparing against a constant register) and
    /// then restores both operands.
    fn br_general(&mut self, n: &Expr, t: &str, f: &str) -> R<()> {
        let (a, b, o) = match n {
            Expr::Bin(o, x, y) => (x, y, o.clone()),
            _ => unreachable!(),
        };
        let av = self.val(a)?;
        let bv = self.val(b)?;
        if let (Val::Num(x), Val::Num(y)) = (&av, &bv) {
            let r = match o.as_str() {
                "==" => x == y,
                "!=" => x != y,
                "<" => x < y,
                ">" => x > y,
                "<=" => x <= y,
                ">=" => x >= y,
                _ => return self.er("bad operator"),
            };
            self.e(format!("jmp {}", if r { t } else { f }));
            return Ok(());
        }
        let avs = match av {
            Val::Num(k) => Val::Reg(self.kc_const(k)),
            Val::Reg(r) => Val::Reg(r),
        };
        let bvs = match bv {
            Val::Num(k) => Val::Reg(self.kc_const(k)),
            Val::Reg(r) => Val::Reg(r),
        };
        if let (Val::Reg(x), Val::Reg(y)) = (&avs, &bvs) {
            if x == y {
                let r = matches!(o.as_str(), "==" | "<=" | ">=");
                self.e(format!("jmp {}", if r { t } else { f }));
                return Ok(());
            }
        }
        let (sa, sb) = match (&avs, &bvs) {
            (Val::Reg(x), Val::Reg(y)) => (x.clone(), y.clone()),
            _ => unreachable!(),
        };
        let c = self.tmp();
        let (l1, l2, gt, lt) = (self.l(), self.l(), self.l(), self.l());
        let ft: [&str; 3] = match o.as_str() {
            "<" => [t, f, f],
            "<=" => [t, t, f],
            ">" => [f, f, t],
            ">=" => [f, t, t],
            "==" => [f, t, f],
            "!=" => [t, f, t],
            _ => return self.er("bad operator"),
        };
        // l1: simultaneous countdown of both operands
        self.lab(&l1);
        self.e(format!("jz {},{}", sa, l2));
        self.e(format!("jz {},{}", sb, l2));
        self.e(format!("dec {}", sa));
        self.e(format!("dec {}", sb));
        self.e(format!("inc {}", c));
        self.e(format!("jmp {}", l1));
        self.lab(&l2);
        self.e(format!("jnz {},{}", sa, gt));
        self.e(format!("jnz {},{}", sb, lt));
        // rs(tg): restore c into sa and sb, then jump tg
        let rs = |cc: &mut Cc, tg: &str| -> R<()> {
            let (r, z) = (cc.l(), cc.l());
            cc.lab(&r);
            cc.e(format!("jz {},{}", c, z));
            cc.e(format!("dec {}", c));
            cc.e(format!("inc {}", sa));
            cc.e(format!("inc {}", sb));
            cc.e(format!("jmp {}", r));
            cc.lab(&z);
            cc.e(format!("jmp {}", tg));
            Ok(())
        };
        rs(self, ft[1])?;
        self.lab(&gt);
        rs(self, ft[2])?;
        self.lab(&lt);
        rs(self, ft[0])
    }

    // ---------------------------------------------------------- functions --
    fn callv(&mut self, f: &str, args: &[Val]) -> R<String> {
        if !self.fns.contains_key(f) {
            return self.er(&format!("unknown function {}", f));
        }
        if self.depth > 20 {
            return self.er("inline depth > 20 (no recursion)");
        }
        let ps = self.fns[f].ps.clone();
        if args.len() != ps.len() {
            return self.er(&format!("{} takes {} args", f, ps.len()));
        }
        let safe = self.fns[f].safe.clone();
        let body = self.fns[f].body.clone();
        let sv_p = std::mem::replace(&mut self.p, 0);
        let sv_t = std::mem::replace(&mut self.t, body);
        let globals = self.sc[0].clone();
        let sv_sc = std::mem::replace(&mut self.sc, vec![globals]);
        let sv_ret = self.ret.take();
        let sv_brk = std::mem::take(&mut self.brk);
        let sv_cur = std::mem::replace(&mut self.cur, f.to_string());
        let rv = self.tmp();
        let end = self.l();
        let m = self.held.len();
        let mut s2: HashMap<String, String> = HashMap::new();
        for (i, n) in ps.iter().enumerate() {
            let a = &args[i];
            if let Val::Reg(r) = a {
                if self.held.contains(r) && safe.get(n).copied().unwrap_or(false) {
                    s2.insert(n.clone(), r.clone());
                    continue;
                }
            }
            let v = self.tmp();
            match a {
                Val::Num(k) => self.inc(&v, *k),
                Val::Reg(r) => {
                    self.mv(&v, r, "inc");
                }
            }
            s2.insert(n.clone(), v);
        }
        self.sc.push(s2);
        self.ret = Some((rv.clone(), end.clone()));
        self.depth += 1;
        let res = self.stmt();
        self.depth -= 1;
        self.lab(&end);
        if f == "wait" {
            let ps = self.sc.last().unwrap().clone();
            for n in ps.values() {
                self.e(format!(".keep {}", n));
            }
        }
        self.rel(m);
        self.p = sv_p;
        self.t = sv_t;
        self.sc = sv_sc;
        self.ret = sv_ret;
        self.brk = sv_brk;
        self.cur = sv_cur;
        res?;
        Ok(rv)
    }

    fn asg(&mut self) -> R<()> {
        let a = self.pk().unwrap_or("").to_string();
        let b = self
            .t
            .get(self.p + 1)
            .map(|x| x.v.clone())
            .unwrap_or_default();
        if a == "++" || a == "--" {
            self.p += 1;
            let x = self.nx().unwrap_or_default();
            let x = self.look(&x)?;
            self.e(format!("{} {}", if a == "++" { "inc" } else { "dec" }, x));
            return Ok(());
        }
        if a.chars()
            .next()
            .map(|c| c.is_alphabetic() || c == '_')
            .unwrap_or(false)
            && !b.is_empty()
        {
            if b == "++" || b == "--" {
                let x = self.nx().unwrap_or_default();
                let x = self.look(&x)?;
                self.p += 1;
                self.e(format!("{} {}", if b == "++" { "inc" } else { "dec" }, x));
                return Ok(());
            }
            if ["=", "+=", "-=", "*=", "/=", "%="].contains(&b.as_str()) {
                let nme = self.nx().unwrap_or_default();
                let x = self.look(&nme)?;
                self.p += 1;
                if b == "+=" || b == "-=" {
                    let ex = self.expr(1)?;
                    let o = self.val(&ex)?;
                    let o = if let Val::Reg(r) = &o {
                        if r == &x {
                            let t = self.tmp();
                            self.mv(&t, &x, "inc");
                            Val::Reg(t)
                        } else {
                            o
                        }
                    } else {
                        o
                    };
                    match o {
                        Val::Num(k) => {
                            if b == "+=" {
                                self.inc(&x, k)
                            } else {
                                self.dec(&x, k)
                            }
                        }
                        Val::Reg(r) => {
                            let op = if b == "+=" { "inc" } else { "dec" };
                            self.mv(&x, &r, op);
                        }
                    }
                    return Ok(());
                }
                let rhs = if b == "=" {
                    self.expr(1)?
                } else {
                    let y = self.expr(1)?;
                    Expr::Bin(
                        b[..1].to_string(),
                        Box::new(Expr::Var(nme.clone())),
                        Box::new(y),
                    )
                };
                let o = self.val(&rhs)?;
                self.setv(&x, o);
                return Ok(());
            }
        }
        let e = self.expr(1)?;
        self.val(&e)?;
        Ok(())
    }

    fn stmt(&mut self) -> R<()> {
        if self.is("{") {
            let m = self.held.len();
            self.sc.push(HashMap::new());
            while self.pk() != Some("}") {
                if self.pk().is_none() {
                    return self.er("missing }");
                }
                self.stmt()?;
            }
            self.p += 1;
            self.sc.pop();
            self.rel(m);
            return Ok(());
        }
        if self.is(";") {
            return Ok(());
        }
        if self.is("int") {
            loop {
                let n = self.nx().unwrap_or_default();
                let x = self.decl(&n);
                let m = self.held.len();
                if self.is("=") {
                    let e = self.expr(1)?;
                    let o = self.val(&e)?;
                    self.setv(&x, o);
                } else if self.depth > 0 {
                    self.clr(&x);
                }
                self.rel(m);
                if !self.is(",") {
                    break;
                }
            }
            self.ex(";")?;
            return Ok(());
        }
        if self.is("if") {
            self.ex("(")?;
            let m = self.held.len();
            let (a, b, f) = (self.l(), self.l(), self.l());
            let c = self.expr(1)?;
            self.br(&c, &a, &b)?;
            self.ex(")")?;
            self.rel(m);
            self.lab(&a);
            self.stmt()?;
            if self.is("else") {
                self.e(format!("jmp {}", f));
                self.lab(&b);
                self.stmt()?;
                self.lab(&f);
            } else {
                self.lab(&b);
            }
            return Ok(());
        }
        if self.is("while") {
            self.ex("(")?;
            let m = self.held.len();
            let (a, b, f) = (self.l(), self.l(), self.l());
            self.lab(&a);
            let c = self.expr(1)?;
            self.br(&c, &b, &f)?;
            self.ex(")")?;
            self.rel(m);
            self.lab(&b);
            self.brk.push((f.clone(), a.clone()));
            self.stmt()?;
            self.brk.pop();
            self.e(format!("jmp {}", a));
            self.lab(&f);
            return Ok(());
        }
        if self.is("do") {
            let (a, cl, f) = (self.l(), self.l(), self.l());
            self.lab(&a);
            self.brk.push((f.clone(), cl.clone()));
            self.stmt()?;
            self.brk.pop();
            self.lab(&cl);
            self.ex("while")?;
            self.ex("(")?;
            let m = self.held.len();
            let c = self.expr(1)?;
            self.br(&c, &a, &f)?;
            self.ex(")")?;
            self.ex(";")?;
            self.rel(m);
            self.lab(&f);
            return Ok(());
        }
        if self.is("for") {
            self.ex("(")?;
            let m0 = self.held.len();
            self.sc.push(HashMap::new());
            self.stmt()?;
            let c = if self.pk() != Some(";") {
                Some(self.expr(1)?)
            } else {
                None
            };
            self.ex(";")?;
            let sp = self.p;
            let mut d = 0;
            loop {
                let v = self.nx().ok_or_else(|| ParseError("bad for".into()))?;
                if v == "(" {
                    d += 1;
                }
                if v == ")" {
                    if d == 0 {
                        break;
                    }
                    d -= 1;
                }
            }
            let (a, b, f, st) = (self.l(), self.l(), self.l(), self.l());
            self.lab(&a);
            if let Some(c) = c {
                let m = self.held.len();
                self.br(&c, &b, &f)?;
                self.rel(m);
            }
            self.lab(&b);
            self.brk.push((f.clone(), st.clone()));
            self.stmt()?;
            self.brk.pop();
            self.lab(&st);
            let ae = self.p;
            let m2 = self.held.len();
            self.p = sp;
            self.asg()?;
            self.rel(m2);
            self.p = ae;
            self.e(format!("jmp {}", a));
            self.lab(&f);
            self.sc.pop();
            self.rel(m0);
            return Ok(());
        }
        if self.pk() == Some("break") || self.pk() == Some("continue") {
            let w = self.nx().unwrap_or_default();
            if self.brk.is_empty() {
                return self.er(&format!("{} outside loop", w));
            }
            let tgt = {
                let top = self.brk.last().unwrap();
                if w == "break" {
                    top.0.clone()
                } else {
                    top.1.clone()
                }
            };
            self.e(format!("jmp {}", tgt));
            self.ex(";")?;
            return Ok(());
        }
        if self.is("return") {
            let (rv, rl) = self
                .ret
                .clone()
                .ok_or_else(|| ParseError("return outside function".into()))?;
            let m = self.held.len();
            let o = if self.pk() == Some(";") {
                Val::Num(0)
            } else {
                {
                    let ex = self.expr(1)?;
                    self.val(&ex)?
                }
            };
            self.setv(&rv, o);
            self.e(format!("jmp {}", rl));
            self.ex(";")?;
            self.rel(m);
            return Ok(());
        }
        if self.pk() == Some("halt") {
            self.p += 1;
            self.ex("(")?;
            self.ex(")")?;
            self.ex(";")?;
            self.e("halt".into());
            return Ok(());
        }
        if self.pk() == Some("tick") && self.t.get(self.p + 1).map(|x| x.v.as_str()) == Some("{") {
            self.p += 1;
            return self.tick_block();
        }
        let m = self.held.len();
        self.asg()?;
        self.ex(";")?;
        self.rel(m);
        Ok(())
    }
}

/// Either a compile-time constant or a machine register.
#[derive(Clone)]
pub(crate) enum Val {
    Num(i64),
    Reg(String),
}
impl Val {
    fn is_num(&self) -> bool {
        matches!(self, Val::Num(_))
    }
    fn num(&self) -> i64 {
        match self {
            Val::Num(n) => *n,
            Val::Reg(_) => 0,
        }
    }
}

/// `_k<digits>`: a constant-combinator register created by `kc_const`.
fn is_kconst(v: &str) -> bool {
    match v.strip_prefix("_k") {
        Some(r) => !r.is_empty() && r.chars().all(|c| c.is_ascii_digit()),
        None => false,
    }
}

/// Run a generated asm fragment on a tiny interpreter and return the value of
/// `res` when it finishes (used to fold pure calls at compile time).
fn eval_fragment(text: &str, res: &str) -> Option<i64> {
    let prog = crate::asm::parse(&format!("{}\n.out {} signal-A", text, res)).ok()?;
    let mut vs: HashMap<String, i64> = HashMap::new();
    for v in &prog.order {
        vs.insert(v.clone(), 0);
    }
    let mut pc: usize = 0;
    for _ in 0..100000 {
        if pc >= prog.ins.len() {
            return Some(vs.get(res).copied().unwrap_or(0));
        }
        match &prog.ins[pc] {
            crate::ir::Op::Inc(x) => {
                *vs.entry(x.clone()).or_insert(0) += 1;
                pc += 1;
            }
            crate::ir::Op::Dec(x) => {
                let e = vs.entry(x.clone()).or_insert(0);
                if *e > 0 {
                    *e -= 1;
                }
                pc += 1;
            }
            crate::ir::Op::Jmp(t) => pc = *t,
            crate::ir::Op::Jz(x, t) => {
                pc = if vs.get(x).copied().unwrap_or(0) == 0 {
                    *t
                } else {
                    pc + 1
                };
            }
            crate::ir::Op::Jnz(x, t) => {
                pc = if vs.get(x).copied().unwrap_or(0) != 0 {
                    *t
                } else {
                    pc + 1
                };
            }
            crate::ir::Op::Nop => pc += 1,
            _ => return None,
        }
    }
    None
}

// ------------------------------------------------------------ preprocessor --

/// Split source into lines with `#define`/`#for` expansion (`unroll` in the
/// reference). Returns the expanded source text.
fn unroll(s: &str) -> R<String> {
    let mut k: HashMap<String, String> = HashMap::new();
    // strip block comments, keep line numbers
    let stripped = strip_block_comments(s);
    let ls0: Vec<String> = stripped
        .lines()
        .flat_map(|l| {
            let l = l.split("//").next().unwrap_or("").to_string();
            // #recipes p1 p2 : r1 r2  ->  bus/request/outbus + defines
            if let Some(rest) = l.trim().strip_prefix("#recipes") {
                let body = rest.split('/').next().unwrap_or("").trim().to_string();
                let a: Vec<&str> = body.split_whitespace().collect();
                let i = a.iter().position(|x| *x == ":");
                let (p, r): (Vec<&str>, Vec<&str>) = match i {
                    Some(i) => (a[..i].to_vec(), a[i + 1..].to_vec()),
                    None => (a.clone(), vec![]),
                };
                vec![
                    format!(
                        "#bus st {}",
                        p.iter()
                            .chain(r.iter())
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(" ")
                    ),
                    format!("#request rq {}", p.join(" ")),
                    format!("#outbus mk panel {}", p.join(" ")),
                    format!("#define NP {}", p.len()),
                    format!("#define NI {}", p.len() + r.len()),
                    "#define NQ 1".to_string(),
                ]
            } else {
                vec![l]
            }
        })
        .collect();
    for l in &ls0 {
        if let Some(rest) = l.trim().strip_prefix('#') {
            let parts: Vec<&str> = rest.split_whitespace().collect();
            let d = parts[0];
            let a: Vec<&str> = parts[1..].to_vec();
            if d == "define" {
                if a.len() >= 2 {
                    k.insert(a[0].to_string(), a[1].to_string());
                }
            } else if d == "bus" || d == "request" || d == "need" || d == "table" {
                if !a.is_empty() {
                    k.insert(format!("{}_n", a[0]), (a.len() - 1).to_string());
                }
            } else if d == "outbus" && !a.is_empty() {
                let n = if a.get(1) == Some(&"panel") {
                    a.len() - 2
                } else {
                    a.len() - 1
                };
                k.insert(format!("{}_n", a[0]), n.to_string());
            }
        }
    }
    let num = |v: Option<&String>| -> Option<i64> {
        let mut v = v.cloned();
        for _ in 0..9 {
            let x = v.as_ref()?;
            if !x.is_empty() && x.chars().all(|c| c.is_ascii_digit()) {
                return x.parse().ok();
            }
            v = k.get(x.as_str()).cloned();
        }
        None
    };
    fn ex(ls: &[String], num: &dyn Fn(Option<&String>) -> Option<i64>) -> R<Vec<String>> {
        let mut o = vec![];
        let mut i = 0;
        while i < ls.len() {
            let m = ls[i].trim().strip_prefix("#for").map(|rest| {
                let p: Vec<&str> = rest.split_whitespace().collect();
                (
                    p.first().cloned().unwrap_or(""),
                    p.get(1).cloned().unwrap_or(""),
                    p.get(2).cloned().unwrap_or(""),
                )
            });
            match m {
                None => {
                    o.push(ls[i].clone());
                    i += 1;
                }
                Some((var, lo, hi)) => {
                    let mut j = i + 1;
                    let mut d = 1;
                    let mut bd = vec![];
                    while j < ls.len() {
                        if ls[j].trim().starts_with("#for") {
                            d += 1;
                        } else if ls[j].trim().starts_with("#endfor") {
                            d -= 1;
                            if d == 0 {
                                break;
                            }
                        }
                        bd.push(ls[j].clone());
                        j += 1;
                    }
                    if j >= ls.len() {
                        return Err(ParseError("#for without #endfor".into()));
                    }
                    let lo = num(Some(&lo.to_string()))
                        .ok_or_else(|| ParseError(format!("#for: unknown bound {}", lo)))?;
                    let hi = num(Some(&hi.to_string()))
                        .ok_or_else(|| ParseError(format!("#for: unknown bound {}", hi)))?;
                    let re = format!("${}", var);
                    for kv in lo..=hi {
                        let body: Vec<String> = bd
                            .iter()
                            .map(|l| sub_var(l, &re, &kv.to_string()))
                            .collect();
                        o.extend(ex(&body, num)?);
                    }
                    i = j + 1;
                }
            }
        }
        Ok(o)
    }
    let out = ex(&ls0, &num)?;
    Ok(out.join("\n"))
}

/// Replace `$k` occurrences not followed by another identifier character.
fn sub_var(l: &str, dollar_var: &str, val: &str) -> String {
    let mut out = String::new();
    let b = l.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'$' && l[i + 1..].starts_with(&dollar_var[1..]) {
            let after = i + dollar_var.len();
            let next_ok =
                after >= b.len() || !(b[after].is_ascii_alphanumeric() || b[after] == b'_');
            if next_ok {
                out.push_str(val);
                i = after;
                continue;
            }
        }
        let ch = l[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}
fn strip_block_comments(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        match rest[i + 2..].find("*/") {
            Some(j) => {
                out.push_str(&"\n".repeat(rest[i + 2..i + 2 + j].matches('\n').count()));
                rest = &rest[i + 2 + j + 2..];
            }
            None => break,
        }
    }
    out.push_str(rest);
    out
}

impl Cc {
    /// Tokenize (with `#define` substitution and directive extraction).
    fn tok(&mut self, s: &str, f: &str) -> R<Vec<Tok>> {
        let mut o = vec![];
        let src2 = s.trim_start_matches('\u{feff}');
        let stripped = strip_block_comments(&unroll(src2)?);
        for (i, l) in stripped.lines().enumerate() {
            let l = l.split("//").next().unwrap_or("").to_string();
            if let Some(rest) = l.trim().strip_prefix('#') {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                let d = parts[0];
                let a: Vec<&str> = parts[1..].to_vec();
                match d {
                    "define" => {
                        if a.len() >= 2 {
                            self.defs.insert(a[0].to_string(), a[1].to_string());
                        }
                    }
                    "shareports" => self.share_in = true,
                    "table" => {
                        for (j, v) in a.iter().enumerate().skip(1) {
                            self.defs.insert(format!("{}{}", a[0], j), v.to_string());
                        }
                        self.defs
                            .insert(format!("{}_n", a[0]), (a.len() - 1).to_string());
                    }
                    "probe" => self.hdr.push(".probe".into()),
                    "duo" => self.hdr.push(".duo".into()),
                    "buffer" => self.hdr.push(format!(".buffer {}", a[0])),
                    "screen" => {
                        self.hdr.push(format!(".screen {}", a.join(" ")));
                        let name = a[0];
                        let w: usize = a[1].parse().map_err(|_| {
                            ParseError(format!("{} line {}: bad screen width", f, i + 1))
                        })?;
                        let h: usize = a[2].parse().map_err(|_| {
                            ParseError(format!("{} line {}: bad screen height", f, i + 1))
                        })?;
                        let add = a.contains(&"add");
                        self.gen.push(gen_screen(name, w, h, add));
                    }
                    "display" => {
                        self.hdr.push(format!(".disp {} {}", a[0], a[1]));
                        let nn: usize = a[1].parse().map_err(|_| {
                            ParseError(format!("{} line {}: bad display digits", f, i + 1))
                        })?;
                        self.gen.push(gen_show(a[0], nn));
                    }
                    "in" | "out" | "keep" | "panel" | "reqc" | "reqin" | "var" => {
                        self.hdr.push(format!(".{} {}", d, a.join(" ")));
                    }
                    "bus" => {
                        for (i2, sg) in a[1..].iter().enumerate() {
                            self.hdr.push(format!(".in {}{} {}", a[0], i2 + 1, sg));
                        }
                        self.defs
                            .insert(format!("{}_n", a[0]), (a.len() - 1).to_string());
                    }
                    "request" => {
                        let ls: Vec<String> =
                            a[1..].iter().map(|n| format!("recipe:{}", n)).collect();
                        for (i2, q) in ls.iter().enumerate() {
                            self.hdr.push(format!(".in {}{} {}", a[0], i2 + 1, q));
                        }
                        self.hdr.push(format!(
                            ".reqc {}",
                            ls.iter()
                                .map(|q| format!("{}=0", q))
                                .collect::<Vec<_>>()
                                .join(" ")
                        ));
                        self.defs
                            .insert(format!("{}_n", a[0]), ls.len().to_string());
                    }
                    "need" => {
                        let ls = &a[1..];
                        for (i2, q) in ls.iter().enumerate() {
                            self.hdr.push(format!(
                                ".in {}{} {}",
                                a[0],
                                i2 + 1,
                                q.split(':').next().unwrap_or("")
                            ));
                        }
                        self.hdr.push(format!(".reqin {}", ls.to_vec().join(" ")));
                        self.defs
                            .insert(format!("{}_n", a[0]), ls.len().to_string());
                    }
                    "outbus" => {
                        let pn = a.get(1) == Some(&"panel");
                        let ls: Vec<String> = a[(if pn { 2 } else { 1 })..]
                            .iter()
                            .map(|n| {
                                if n.starts_with("signal-") || n.starts_with("recipe:") {
                                    n.to_string()
                                } else {
                                    format!("recipe:{}", n)
                                }
                            })
                            .collect();
                        for (i2, sg) in ls.iter().enumerate() {
                            self.hdr
                                .push(format!(".out {}{} {} wire", a[0], i2 + 1, sg));
                        }
                        if pn {
                            self.hdr.push(format!(
                                ".panel {}",
                                (0..ls.len())
                                    .map(|i2| format!("{}{}:{}", a[0], i2 + 1, ls[i2]))
                                    .collect::<Vec<_>>()
                                    .join(" ")
                            ));
                        }
                        self.defs
                            .insert(format!("{}_n", a[0]), ls.len().to_string());
                    }
                    _ => {}
                }
                continue;
            }
            for v in lex_tokens(&l) {
                let v = self.defs.get(&v).cloned().unwrap_or(v);
                o.push(Tok {
                    v,
                    ln: i + 1,
                    f: f.to_string(),
                });
            }
        }
        Ok(o)
    }
}

// ------------------------------------------------------------- codegen utils --

/// Lex a C line into tokens (the reference token regex).
fn lex_tokens(l: &str) -> Vec<String> {
    let b = l.as_bytes();
    let mut o = vec![];
    let mut i = 0;
    while i < b.len() {
        let c = b[i] as char;
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_digit() {
            let mut j = i;
            while j < b.len() && (b[j] as char).is_ascii_digit() {
                j += 1;
            }
            o.push(l[i..j].to_string());
            i = j;
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let mut j = i;
            while j < b.len() && ((b[j] as char).is_alphanumeric() || b[j] == b'_') {
                j += 1;
            }
            o.push(l[i..j].to_string());
            i = j;
            continue;
        }
        let two = if i + 1 < b.len() { &l[i..i + 2] } else { "" };
        if matches!(two, "<=" | ">=" | "==" | "!=" | "&&" | "||" | "++" | "--") {
            o.push(two.to_string());
            i += 2;
            continue;
        }
        if matches!(c, '+' | '-' | '*' | '/' | '%') && i + 1 < b.len() && b[i + 1] == b'=' {
            o.push(format!("{}=", c));
            i += 2;
            continue;
        }
        let ch = l[i..].chars().next().unwrap();
        o.push(ch.to_string());
        i += ch.len_utf8();
    }
    o
}

/// `show()` digit-splitting helper generated for `#display`.
fn gen_show(nm: &str, nn: usize) -> String {
    let vn = |i: usize, k: usize| format!("{}_d{}_{}", nm, i, k);
    let names: Vec<String> = (0..nn * 10).map(|j| vn(j / 10, j % 10)).collect();
    let mut s = format!(
        "int {};\nvoid show_{}(int a){{int b=0;\n",
        names.join(","),
        nm
    );
    // recursive expansion of the reference's `ch(k)` closure
    fn ch(vn: &dyn Fn(usize, usize) -> String, sr: &str, i: usize, k: usize, z: &str) -> String {
        if k == 9 {
            return format!("{}++;", vn(i, 9));
        }
        let body = if k == 0 {
            z.to_string()
        } else {
            format!("{}++;", vn(i, k))
        };
        format!(
            "if(!{sr}){body}else{{{sr}--;{nest}}}",
            sr = sr,
            nest = ch(vn, sr, i, k + 1, z)
        )
    }
    for i in 0..nn {
        let sr = if i % 2 == 1 { "b" } else { "a" };
        let ds = if i % 2 == 1 { "a" } else { "b" };
        let z = if i == 0 {
            format!("{{{}++;}}", vn(i, 0))
        } else if i == nn - 1 {
            "{}".to_string()
        } else {
            format!("{{if({}){}++;}}", ds, vn(i, 0))
        };
        if i < nn - 1 {
            s += &format!("while({}>=10){{{}-=10;{}++;}}\n", sr, sr, ds);
        }
        for k in 0..10 {
            s += &format!("{}--;", vn(i, k));
        }
        s += "\n";
        s += &ch(&vn, sr, i, 0, &z);
        s += "\n";
    }
    s += "}";
    s
}

/// `plot()` helper generated for `#screen` (countdown dispatch over x/y).
fn gen_screen(nm: &str, w: usize, h: usize, add: bool) -> String {
    let v = |x: usize, y: usize| format!("{}_{}_{}", nm, x, y);
    let names: Vec<String> = (0..w * h).map(|j| v(j % w, j / w)).collect();
    let mut o = format!(
        "int {};\nvoid plot_{}(int x,int y,int c){{\n",
        names.join(","),
        nm
    );
    let row = |y: usize, v: &dyn Fn(usize, usize) -> String, w: usize, add: bool| -> String {
        let mut r = String::new();
        for x in 0..w {
            let ww = format!(
                "if(!x){{{}}}",
                if add {
                    format!("while(c){{c--;{}++;}}", v(x, y))
                } else {
                    format!(
                        "while({}){}--;while(c){{c--;{}++;}}",
                        v(x, y),
                        v(x, y),
                        v(x, y)
                    )
                }
            );
            let tail = format!("{}else{{x--;", ww);
            r += if x < w - 1 { tail.as_str() } else { &ww };
        }
        r += &"}".repeat(w.saturating_sub(1));
        r
    };
    for y in 0..h {
        let ww = format!("if(!y){{{}}}", row(y, &v, w, add));
        let tail = format!("{}else{{y--;", ww);
        o += if y < h - 1 { tail.as_str() } else { &ww };
    }
    o += &"}".repeat(h.saturating_sub(1));
    o += "}";
    o
}
