//! Tick-block compiler: `tick { ... }` compiles to one synchronous machine
//! tick. Continued from `cfront.rs`; a faithful port of the reference
//! `tickBlock`.
//!
//! Every condition reads the values from the start of the tick and every
//! assignment happens at its end. Allowed inside: `{ }`, `if`/`else`,
//! `for` (compile-time unrolled), `wire name = condition;`, flag = 0|1,
//! `at(base,i)` = 0|1, `pix(screen,x,y)` = 0|1 (screen declared as a "lamp
//! pair"), `plot(...)` (ROM entries on an rgb screen), and any compile-time
//! code (integer arithmetic, comparisons, `&& || !`, user functions, local
//! ints, while loops).

use crate::asm::ParseError;
use crate::cfront::{Cc, Cfn, Expr, Tok};
use std::collections::{HashMap, HashSet};

/// The error type of the tick compiler entry point (`ccomp`).
#[derive(Debug)]
pub struct TickErr(pub ParseError);

impl From<ParseError> for TickErr {
    fn from(e: ParseError) -> TickErr {
        TickErr(e)
    }
}

impl std::fmt::Display for TickErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Result alias of the tick compiler entry point.
pub type R<T> = Result<T, TickErr>;

/// A literal of a tick condition: a flag test, or a pin test (an input port,
/// optionally against a threshold `k`), possibly negated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lit {
    pub x: Option<String>,
    pub pin: Option<String>,
    pub neg: bool,
    pub k: i64,
}

/// A condition in disjunctive normal form: an OR of AND-terms.
pub type Dnf = Vec<Vec<Lit>>;

/// A compile-time value of a variable inside a tick block: an integer, or a
/// named sub-condition (a `wire`) carrying its definition id.
#[derive(Clone, Debug)]
pub enum EnvVal {
    Num(i64),
    Dnf(Dnf, usize),
}

/// Internal control flow of the tick-block statement compiler: a parse error,
/// or a `return` unwinding to the innermost called function.
enum TickFlow {
    Err(ParseError),
    Ret(i64),
}

impl From<ParseError> for TickFlow {
    fn from(e: ParseError) -> TickFlow {
        TickFlow::Err(e)
    }
}

/// One collected rule of the tick block: `set`/`clr` a flag (or `rom`-write a
/// pixel) when its DNF condition holds.
struct Rule {
    x: String,
    /// Some(true) = set (flag to 1), Some(false) = clear, None = ROM write
    set: Option<bool>,
    rom: Option<i64>,
    d: Dnf,
}

/// Mutable state threaded through the tick-block compiler.
#[derive(Default)]
struct TickState {
    rules: Vec<Rule>,
    rule_ix: HashMap<String, usize>,
    /// wire definition id -> if-depth at which it was defined
    wire_ifd: HashMap<usize, usize>,
}

/// The largest condition (number of terms) a tick block may build.
const MAXC: usize = 4000;

impl Cc {
    /// `tick { ... }`: compile the block to one synchronous machine tick.
    pub(super) fn tick_block(&mut self) -> Result<(), ParseError> {
        self.tick_env = vec![HashMap::new()];
        let mut ts = TickState::default();
        self.ex("{")?;
        self.p -= 1;
        match self.st(&vec![vec![]], 0, &mut ts) {
            Ok(()) => {}
            Err(TickFlow::Err(e)) => return Err(e),
            Err(TickFlow::Ret(_)) => return self.er("tick: return outside function"),
        }
        // shrink the decider: (A && x) || (A && !x) -> A, and
        // (A && x) || (A && B && !x) -> (A && x) || (A && B)
        self.e("tick".to_string());
        for r in &ts.rules {
            let filtered: Dnf =
                r.d.iter()
                    .filter(|c| {
                        !c.iter().any(|l| {
                            l.pin.is_none()
                                && l.x.as_deref() == Some(r.x.as_str())
                                && r.set != Some(l.neg)
                        })
                    })
                    .map(|c| {
                        c.iter()
                            .filter(|l| l.pin.is_some() || l.x.as_deref() != Some(r.x.as_str()))
                            .cloned()
                            .collect()
                    })
                    .collect();
            let simplified = self.simp(&filtered)?;
            for c in self.shrink(&simplified)? {
                let head = if let Some(rc) = r.rom {
                    format!("rom {} {}", r.x, rc)
                } else if r.set == Some(true) {
                    format!("set {}", r.x)
                } else {
                    format!("clr {}", r.x)
                };
                self.e(format!(
                    "{} : {}",
                    head,
                    c.iter().map(Self::key).collect::<Vec<_>>().join(" ")
                ));
            }
        }
        self.e("endtick".to_string());
        Ok(())
    }

    /// The canonical text of a literal (used to deduplicate and compare).
    fn key(l: &Lit) -> String {
        format!(
            "{}{}{}{}",
            if l.neg { "!" } else { "" },
            if l.pin.is_some() { "@" } else { "" },
            l.pin.as_deref().or(l.x.as_deref()).unwrap_or(""),
            if l.k != 0 {
                format!(">{}", l.k)
            } else {
                String::new()
            }
        )
    }

    /// The complement of a literal.
    fn neg(l: &Lit) -> Lit {
        Lit {
            x: l.x.clone(),
            pin: l.pin.clone(),
            neg: !l.neg,
            k: l.k,
        }
    }

    /// An AND-term, or `None` when it is contradictory (x and !x).
    fn cube(ls: &[Lit]) -> Option<Vec<Lit>> {
        let mut order: Vec<Lit> = vec![];
        let mut seen: HashMap<String, usize> = HashMap::new();
        for l in ls {
            if seen.contains_key(&Self::key(&Self::neg(l))) {
                return None;
            }
            let key = Self::key(l);
            if let std::collections::hash_map::Entry::Vacant(e) = seen.entry(key) {
                e.insert(order.len());
                order.push(l.clone());
            }
        }
        Some(order)
    }

    /// Deduplicate and minimise a DNF: drop terms subsumed by shorter ones.
    fn simp(&self, d: &Dnf) -> Result<Dnf, ParseError> {
        let mut u: Vec<(String, Vec<Lit>)> = vec![];
        let mut ix: HashMap<String, usize> = HashMap::new();
        for c in d {
            let mut ks: Vec<String> = c.iter().map(Self::key).collect();
            ks.sort();
            let k = ks.join(" ");
            match ix.get(&k) {
                Some(&i) => u[i].1 = c.clone(),
                None => {
                    ix.insert(k, u.len());
                    u.push((String::new(), c.clone()));
                }
            }
        }
        let mut l: Vec<Vec<Lit>> = u.into_iter().map(|(_, c)| c).collect();
        l.sort_by_key(|c| c.len());
        let mut out: Dnf = vec![];
        let mut sets: Vec<HashSet<String>> = vec![];
        for c in l {
            let s: HashSet<String> = c.iter().map(Self::key).collect();
            if !sets.iter().any(|t| t.iter().all(|k| s.contains(k))) {
                sets.push(s);
                out.push(c);
            }
        }
        if out.len() > MAXC {
            return self.er("tick: condition too large");
        }
        Ok(out)
    }

    /// OR of two conditions.
    fn or(&self, a: &Dnf, b: &Dnf) -> Result<Dnf, ParseError> {
        let mut both: Dnf = a.clone();
        both.extend(b.iter().cloned());
        self.simp(&both)
    }

    /// AND of two conditions (distribute, drop contradictory terms).
    fn and(&self, a: &Dnf, b: &Dnf) -> Result<Dnf, ParseError> {
        let mut o: Dnf = vec![];
        for x in a {
            for y in b {
                let mut ls: Vec<Lit> = x.clone();
                ls.extend(y.iter().cloned());
                if let Some(c) = Self::cube(&ls) {
                    o.push(c);
                }
            }
        }
        if o.len() > 20 * MAXC {
            return self.er("tick: condition too large");
        }
        self.simp(&o)
    }

    /// Complement of a condition.
    fn not(&self, d: &Dnf) -> Result<Dnf, ParseError> {
        let mut acc: Dnf = vec![vec![]];
        for c in d {
            let nc: Dnf = c.iter().map(|l| vec![Self::neg(l)]).collect();
            acc = self.and(&acc, &nc)?;
        }
        Ok(acc)
    }

    /// The innermost compile-time binding of `n`, if any.
    fn bound(&self, n: &str) -> Option<&EnvVal> {
        for i in (0..self.tick_env.len()).rev() {
            if let Some(v) = self.tick_env[i].get(n) {
                return Some(v);
            }
        }
        None
    }

    /// The fields of the `#screen` header line declaring `nm`.
    fn screen(&self, nm: &str) -> Result<Vec<String>, ParseError> {
        for h in &self.hdr {
            let w: Vec<String> = h.split(' ').map(|s| s.to_string()).collect();
            if w.len() > 1 && w[0] == ".screen" && w[1] == nm {
                return Ok(w);
            }
        }
        self.er(&format!("no #screen named {}", nm))
    }

    /// Compile-time evaluation of an expression to an integer.
    fn num(&mut self, a: &Expr, ifd: usize, ts: &mut TickState) -> Result<i64, ParseError> {
        match a {
            Expr::Num(v) => Ok(*v),
            Expr::Var(n) => {
                if let Some(EnvVal::Num(v)) = self.bound(n) {
                    return Ok(*v);
                }
                self.er("tick: this must be a compile-time constant")
            }
            Expr::Un(x) => {
                let v = self.num(x, ifd, ts)?;
                Ok(if v != 0 { 0 } else { 1 })
            }
            Expr::Bin(o, x, y) => match o.as_str() {
                "&&" => {
                    if self.num(x, ifd, ts)? == 0 {
                        return Ok(0);
                    }
                    Ok(if self.num(y, ifd, ts)? != 0 { 1 } else { 0 })
                }
                "||" => {
                    if self.num(x, ifd, ts)? != 0 {
                        return Ok(1);
                    }
                    Ok(if self.num(y, ifd, ts)? != 0 { 1 } else { 0 })
                }
                "==" => {
                    let xv = self.num(x, ifd, ts)?;
                    let yv = self.num(y, ifd, ts)?;
                    Ok(if xv == yv { 1 } else { 0 })
                }
                "!=" => {
                    let xv = self.num(x, ifd, ts)?;
                    let yv = self.num(y, ifd, ts)?;
                    Ok(if xv != yv { 1 } else { 0 })
                }
                "<" => {
                    let xv = self.num(x, ifd, ts)?;
                    let yv = self.num(y, ifd, ts)?;
                    Ok(if xv < yv { 1 } else { 0 })
                }
                ">" => {
                    let xv = self.num(x, ifd, ts)?;
                    let yv = self.num(y, ifd, ts)?;
                    Ok(if xv > yv { 1 } else { 0 })
                }
                "<=" => {
                    let xv = self.num(x, ifd, ts)?;
                    let yv = self.num(y, ifd, ts)?;
                    Ok(if xv <= yv { 1 } else { 0 })
                }
                ">=" => {
                    let xv = self.num(x, ifd, ts)?;
                    let yv = self.num(y, ifd, ts)?;
                    Ok(if xv >= yv { 1 } else { 0 })
                }
                "+" | "-" | "*" | "/" | "%" => {
                    let xv = self.num(x, ifd, ts)?;
                    let yv = self.num(y, ifd, ts)?;
                    Ok(crate::cfront::fold(o, xv, yv))
                }
                _ => self.er("tick: this must be a compile-time constant"),
            },
            Expr::Call(f, args) if self.is_fn(a) => {
                let mut vs = vec![];
                for x in args {
                    vs.push(self.num(x, ifd, ts)?);
                }
                self.callc(f, &vs, ifd, ts)
            }
            _ => self.er("tick: this must be a compile-time constant"),
        }
    }

    /// Whether an expression is a compile-time constant.
    fn is_num(&self, a: &Expr) -> bool {
        match a {
            Expr::Num(_) => true,
            Expr::Var(n) => matches!(self.bound(n), Some(EnvVal::Num(_))),
            Expr::Un(x) => self.is_num(x),
            Expr::Bin(o, x, y) => {
                matches!(
                    o.as_str(),
                    "+" | "-"
                        | "*"
                        | "/"
                        | "%"
                        | "=="
                        | "!="
                        | "<"
                        | ">"
                        | "<="
                        | ">="
                        | "&&"
                        | "||"
                ) && self.is_num(x)
                    && self.is_num(y)
            }
            Expr::Call(_, args) => self.is_fn(a) && args.iter().all(|x| self.is_num(x)),
            _ => false,
        }
    }

    /// Whether `a` is a call of a user function (not plot()/show()).
    fn is_fn(&self, a: &Expr) -> bool {
        match a {
            Expr::Call(n, _) => {
                self.fns.contains_key(n) && !n.starts_with("plot_") && !n.starts_with("show_")
            }
            _ => false,
        }
    }

    /// The flag / pixel an expression refers to; `None` = outside the screen.
    fn ref_(
        &mut self,
        a: &Expr,
        ifd: usize,
        ts: &mut TickState,
    ) -> Result<Option<String>, ParseError> {
        match a {
            Expr::Var(n) => Ok(Some(self.look(n)?)),
            Expr::Call(f, args) if f == "at" => {
                let base = match args.first() {
                    Some(Expr::Var(n)) => n.clone(),
                    _ => return self.er("tick: expected a flag, at(..) or pix(..)"),
                };
                let i = match args.get(1) {
                    Some(x) => self.num(x, ifd, ts)?,
                    None => 0,
                };
                Ok(Some(self.look(&format!("{}{}", base, i))?))
            }
            Expr::Call(f, args) if f == "pix" => {
                let nm = match args.first() {
                    Some(Expr::Var(n)) => n.clone(),
                    _ => return self.er("tick: expected a flag, at(..) or pix(..)"),
                };
                let h = self.screen(&nm)?;
                if !h.iter().any(|w| w == "pair") {
                    return self.er(&format!(
                        "tick: screen {} must be declared \"lamp pair\"",
                        nm
                    ));
                }
                let x = match args.get(1) {
                    Some(e) => self.num(e, ifd, ts)?,
                    None => 0,
                };
                let y = match args.get(2) {
                    Some(e) => self.num(e, ifd, ts)?,
                    None => 0,
                };
                let w: i64 = h.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
                let ht: i64 = h.get(3).and_then(|s| s.parse().ok()).unwrap_or(0);
                if x >= 0 && y >= 0 && x < w && y < ht {
                    Ok(Some(self.look(&format!("{}_{}_{}", nm, x, y))?))
                } else {
                    Ok(None)
                }
            }
            _ => self.er("tick: expected a flag, at(..) or pix(..)"),
        }
    }

    /// Compile an expression to a DNF condition.
    fn ev(&mut self, a: &Expr, ifd: usize, ts: &mut TickState) -> Result<Dnf, ParseError> {
        if self.is_num(a) {
            let n = self.num(a, ifd, ts)?;
            return Ok(if n != 0 { vec![vec![]] } else { vec![] });
        }
        match a {
            Expr::Un(x) => {
                let d = self.ev(x, ifd, ts)?;
                return self.not(&d);
            }
            Expr::In(p) => {
                return Ok(vec![vec![Lit {
                    x: None,
                    pin: Some(p.clone()),
                    neg: false,
                    k: 0,
                }]])
            }
            Expr::Var(n) => {
                if let Some(EnvVal::Dnf(d, _)) = self.bound(n) {
                    return Ok(d.clone());
                }
            }
            Expr::Bin(o, x, y) => {
                if o == "&&" {
                    let xd = self.ev(x, ifd, ts)?;
                    if xd.is_empty() {
                        return Ok(vec![]);
                    }
                    let yd = self.ev(y, ifd, ts)?;
                    return self.and(&xd, &yd);
                }
                if o == "||" {
                    let xd = self.ev(x, ifd, ts)?;
                    let yd = self.ev(y, ifd, ts)?;
                    return self.or(&xd, &yd);
                }
                // input port against a constant: one condition row
                if matches!(o.as_str(), "<" | ">" | "<=" | ">=")
                    && matches!(&**x, Expr::Rd(_) | Expr::In(_))
                {
                    let port = match &**x {
                        Expr::Rd(p) | Expr::In(p) => p.clone(),
                        _ => unreachable!(),
                    };
                    let v = self.num(y, ifd, ts)?;
                    let gt = |k: i64, port: &str| -> Dnf {
                        if k < 0 {
                            vec![vec![]]
                        } else {
                            vec![vec![Lit {
                                x: None,
                                pin: Some(port.to_string()),
                                neg: false,
                                k,
                            }]]
                        }
                    };
                    return match o.as_str() {
                        ">" => Ok(gt(v, &port)),
                        ">=" => Ok(gt(v - 1, &port)),
                        "<=" => {
                            let d = gt(v, &port);
                            self.not(&d)
                        }
                        "<" => {
                            let d = gt(v - 1, &port);
                            self.not(&d)
                        }
                        _ => unreachable!(),
                    };
                }
                if matches!(o.as_str(), "==" | "!=" | "<" | ">" | "<=" | ">=") {
                    let xv = self.num(x, ifd, ts)?;
                    let yv = self.num(y, ifd, ts)?;
                    let r = match o.as_str() {
                        "==" => xv == yv,
                        "!=" => xv != yv,
                        "<" => xv < yv,
                        ">" => xv > yv,
                        "<=" => xv <= yv,
                        ">=" => xv >= yv,
                        _ => unreachable!(),
                    };
                    return Ok(if r { vec![vec![]] } else { vec![] });
                }
                return self.er(&format!("tick: unsupported operator {} in a condition", o));
            }
            _ => {}
        }
        match self.ref_(a, ifd, ts)? {
            None => Ok(vec![]),
            Some(x) => Ok(vec![vec![Lit {
                x: Some(x),
                pin: None,
                neg: false,
                k: 0,
            }]]),
        }
    }

    /// Parse and discard a parenthesised token group.
    fn skip_parens(&mut self) -> Result<(), ParseError> {
        self.ex("(")?;
        let mut d = 1;
        while d > 0 {
            let v = self
                .nx()
                .ok_or_else(|| ParseError("tick: missing )".into()))?;
            if v == "(" {
                d += 1;
            }
            if v == ")" {
                d -= 1;
            }
        }
        Ok(())
    }

    /// Jump over one statement without evaluating it.
    fn tick_skip(&mut self) -> Result<(), ParseError> {
        if self.is("{") {
            let mut d = 1;
            while d > 0 {
                let v = self
                    .nx()
                    .ok_or_else(|| ParseError("tick: missing }".into()))?;
                if v == "{" {
                    d += 1;
                }
                if v == "}" {
                    d -= 1;
                }
            }
            return Ok(());
        }
        if self.is("if") {
            self.skip_parens()?;
            self.tick_skip()?;
            if self.is("else") {
                self.tick_skip()?;
            }
            return Ok(());
        }
        if self.is("for") || self.is("while") {
            self.skip_parens()?;
            self.tick_skip()?;
            return Ok(());
        }
        loop {
            match self.nx() {
                Some(v) if v == ";" => return Ok(()),
                Some(_) => {}
                None => return self.er("tick: missing ;"),
            }
        }
    }

    /// Compile one statement of a tick block under condition `g`.
    fn st(&mut self, g: &Dnf, ifd: usize, ts: &mut TickState) -> Result<(), TickFlow> {
        if self.is("{") {
            self.tick_env.push(HashMap::new());
            while !self.is("}") {
                if self.pk().is_none() {
                    return self.er("tick: missing }").map_err(TickFlow::from);
                }
                self.st(g, ifd, ts)?;
            }
            self.tick_env.pop();
            return Ok(());
        }
        if self.is(";") {
            return Ok(());
        }
        if g.is_empty() {
            self.tick_skip()?;
            return Ok(());
        }
        if self.is("return") {
            let v = if self.pk() == Some(";") {
                0
            } else {
                let ex = self.expr(1)?;
                self.num(&ex, ifd, ts)?
            };
            self.ex(";")?;
            return Err(TickFlow::Ret(v));
        }
        if self.is("int") {
            loop {
                let n = self.nx().unwrap_or_default();
                let mut v = 0;
                if self.is("=") {
                    let ex = self.expr(1)?;
                    v = self.num(&ex, ifd, ts)?;
                }
                self.tick_env
                    .last_mut()
                    .expect("tick env")
                    .insert(n, EnvVal::Num(v));
                if !self.is(",") {
                    break;
                }
            }
            self.ex(";")?;
            return Ok(());
        }
        if self.is("while") {
            self.ex("(")?;
            let c0 = self.p;
            let mut guard = 0;
            loop {
                self.p = c0;
                let ex = self.expr(1)?;
                let c = self.num(&ex, ifd, ts)?;
                self.ex(")")?;
                if c == 0 {
                    self.tick_skip()?;
                    break;
                }
                guard += 1;
                if guard > 400000 {
                    return self
                        .er("tick: while loop runs too long")
                        .map_err(TickFlow::from);
                }
                self.st(g, ifd, ts)?;
            }
            return Ok(());
        }
        // compile-time variable assignment
        let ct_assign = match self.pk().map(|s| s.to_string()) {
            Some(n) => {
                matches!(self.bound(&n), Some(EnvVal::Num(_)))
                    && self
                        .t
                        .get(self.p + 1)
                        .map(|t| {
                            matches!(
                                t.v.as_str(),
                                "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "++" | "--"
                            )
                        })
                        .unwrap_or(false)
            }
            None => false,
        };
        if ct_assign {
            let n = self.nx().unwrap_or_default();
            let o = self.nx().unwrap_or_default();
            let mut i = self.tick_env.len() - 1;
            while !self.tick_env[i].contains_key(&n) {
                i -= 1;
            }
            if !(g.len() == 1 && g[0].is_empty()) {
                return self
                    .er(&format!(
                        "tick: compile-time variable {} cannot be assigned under a runtime condition",
                        n
                    ))
                    .map_err(TickFlow::from);
            }
            let mut v = match self.tick_env[i].get(&n) {
                Some(EnvVal::Num(v)) => *v,
                _ => 0,
            };
            if o == "++" {
                v += 1;
            } else if o == "--" {
                v -= 1;
            } else {
                let ex = self.expr(1)?;
                let r = self.num(&ex, ifd, ts)?;
                v = match o.as_str() {
                    "=" => r,
                    "+=" => crate::cfront::fold("+", v, r),
                    "-=" => crate::cfront::fold("-", v, r),
                    "*=" => crate::cfront::fold("*", v, r),
                    "/=" => crate::cfront::fold("/", v, r),
                    "%=" => crate::cfront::fold("%", v, r),
                    _ => unreachable!(),
                };
            }
            self.tick_env[i].insert(n, EnvVal::Num(v));
            self.ex(";")?;
            return Ok(());
        }
        if self.pk() == Some("plot") && self.t.get(self.p + 1).map(|x| x.v.as_str()) == Some("(") {
            self.p += 1;
            self.ex("(")?;
            let nm = self.nx().unwrap_or_default();
            self.ex(",")?;
            let xex = self.expr(1)?;
            let x = self.num(&xex, ifd, ts)?;
            self.ex(",")?;
            let yex = self.expr(1)?;
            let y = self.num(&yex, ifd, ts)?;
            self.ex(",")?;
            let cex = self.expr(1)?;
            let c = self.num(&cex, ifd, ts)?;
            self.ex(")")?;
            self.ex(";")?;
            let h = self.screen(&nm)?;
            if h.get(4).map(|s| s.as_str()) != Some("rgb") {
                return self
                    .er("tick: plot() needs an rgb screen")
                    .map_err(TickFlow::from);
            }
            let w: i64 = h.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
            let ht: i64 = h.get(3).and_then(|s| s.parse().ok()).unwrap_or(0);
            if x >= 0 && y >= 0 && x < w && y < ht && c != 0 {
                let px = format!("{}_{}_{}", nm, x, y);
                let k = format!("rom {} {}", px, c);
                self.look(&px)?;
                let old = ts.rule_ix.get(&k).map(|&i| ts.rules[i].d.clone());
                let d = self.or(&old.unwrap_or_default(), g)?;
                match ts.rule_ix.get(&k) {
                    Some(&i) => ts.rules[i].d = d,
                    None => {
                        ts.rule_ix.insert(k, ts.rules.len());
                        ts.rules.push(Rule {
                            x: px,
                            set: None,
                            rom: Some(c),
                            d,
                        });
                    }
                }
            }
            return Ok(());
        }
        if self.is("if") {
            self.ex("(")?;
            let ex = self.expr(1)?;
            let c = self.ev(&ex, ifd, ts)?;
            self.ex(")")?;
            let a = self.and(g, &c)?;
            self.st(&a, ifd + 1, ts)?;
            if self.is("else") {
                let nc = self.not(&c)?;
                let b = self.and(g, &nc)?;
                self.st(&b, ifd + 1, ts)?;
            }
            return Ok(());
        }
        if self.is("for") {
            self.ex("(")?;
            let v = self.nx().unwrap_or_default();
            self.ex("=")?;
            let lo_ex = self.expr(1)?;
            let lo = self.num(&lo_ex, ifd, ts)?;
            self.ex(";")?;
            if self.nx().as_deref() != Some(v.as_str()) {
                return self
                    .er("tick for: for(i=a;i<b;i++)")
                    .map_err(TickFlow::from);
            }
            let cmp = self.nx().unwrap_or_default();
            if cmp != "<" && cmp != "<=" {
                return self.er("tick for: use < or <=").map_err(TickFlow::from);
            }
            let hi_ex = self.expr(1)?;
            let hi = self.num(&hi_ex, ifd, ts)? + if cmp == "<=" { 1 } else { 0 };
            self.ex(";")?;
            if self.nx().as_deref() != Some(v.as_str()) {
                return self
                    .er("tick for: for(i=a;i<b;i++)")
                    .map_err(TickFlow::from);
            }
            self.ex("++")?;
            self.ex(")")?;
            let s0 = self.p;
            self.tick_skip()?;
            let s1 = self.p;
            for i in lo..hi {
                self.p = s0;
                let mut fr = HashMap::new();
                fr.insert(v.clone(), EnvVal::Num(i));
                self.tick_env.push(fr);
                self.st(g, ifd, ts)?;
                self.tick_env.pop();
            }
            self.p = s1;
            return Ok(());
        }
        if self.is("wire") {
            let n = self.nx().unwrap_or_default();
            self.ex("=")?;
            let ex = self.expr(1)?;
            let w = self.ev(&ex, ifd, ts)?;
            let id = self.tick_wire_id;
            self.tick_wire_id += 1;
            ts.wire_ifd.insert(id, ifd);
            self.tick_env
                .last_mut()
                .expect("tick env")
                .insert(n, EnvVal::Dnf(w, id));
            self.ex(";")?;
            return Ok(());
        }
        // re-assignment of a wire (a named sub-condition)
        let wire_reassign = match self.pk().map(|s| s.to_string()) {
            Some(n) => {
                matches!(self.bound(&n), Some(EnvVal::Dnf(..)))
                    && self.t.get(self.p + 1).map(|x| x.v.as_str()) == Some("=")
            }
            None => false,
        };
        if wire_reassign {
            let n = self.nx().unwrap_or_default();
            self.p += 1; // '='
            let mut i = self.tick_env.len() - 1;
            while !self.tick_env[i].contains_key(&n) {
                i -= 1;
            }
            let old_id = match &self.tick_env[i][&n] {
                EnvVal::Dnf(_, id) => *id,
                _ => 0,
            };
            if ts.wire_ifd.get(&old_id).copied().unwrap_or(0) != ifd {
                return self
                    .er(&format!(
                        "tick: wire {} cannot be reassigned inside an if",
                        n
                    ))
                    .map_err(TickFlow::from);
            }
            let ex = self.expr(1)?;
            let w = self.ev(&ex, ifd, ts)?;
            let id = self.tick_wire_id;
            self.tick_wire_id += 1;
            ts.wire_ifd.insert(id, ifd);
            self.tick_env[i].insert(n, EnvVal::Dnf(w, id));
            self.ex(";")?;
            return Ok(());
        }
        let lhs = self.un()?;
        self.ex("=")?;
        let ex = self.expr(1)?;
        let val = self.num(&ex, ifd, ts)?;
        self.ex(";")?;
        if val != 0 && val != 1 {
            return self
                .er("tick: flags and pixels can only be set to 0 or 1")
                .map_err(TickFlow::from);
        }
        let x = match self.ref_(&lhs, ifd, ts)? {
            Some(x) => x,
            None => return Ok(()),
        };
        let k = format!("{} {}", val, x);
        let old = ts.rule_ix.get(&k).map(|&i| ts.rules[i].d.clone());
        let d = self.or(&old.unwrap_or_default(), g)?;
        match ts.rule_ix.get(&k) {
            Some(&i) => ts.rules[i].d = d,
            None => {
                ts.rule_ix.insert(k, ts.rules.len());
                ts.rules.push(Rule {
                    x,
                    set: Some(val != 0),
                    rom: None,
                    d,
                });
            }
        }
        Ok(())
    }

    /// Inline a user function at compile time inside a tick block.
    fn callc(
        &mut self,
        n: &str,
        args: &[i64],
        ifd: usize,
        ts: &mut TickState,
    ) -> Result<i64, ParseError> {
        let (ps, body) = match self.fns.get(n) {
            Some(f) => (f.ps.clone(), f.body.clone()),
            None => return self.er(&format!("unknown function {}", n)),
        };
        if args.len() != ps.len() {
            return self.er(&format!("{}() takes {} arguments", n, ps.len()));
        }
        self.tick_cdepth += 1;
        if self.tick_cdepth > 400 {
            self.tick_cdepth -= 1;
            return self.er("tick: calls nested too deep");
        }
        let t0 = std::mem::replace(&mut self.t, body);
        let p0 = std::mem::replace(&mut self.p, 0);
        let mut frame: HashMap<String, EnvVal> = HashMap::new();
        for (q, a) in ps.iter().zip(args.iter()) {
            frame.insert(q.clone(), EnvVal::Num(*a));
        }
        let env0 = std::mem::replace(&mut self.tick_env, vec![frame]);
        let res = self.st(&vec![vec![]], ifd, ts);
        self.t = t0;
        self.p = p0;
        self.tick_env = env0;
        self.tick_cdepth -= 1;
        match res {
            Ok(()) => Ok(0),
            Err(TickFlow::Ret(v)) => Ok(v),
            Err(TickFlow::Err(e)) => Err(e),
        }
    }

    /// Shrink a condition: `(A && x) || (A && !x)` becomes `A`, and
    /// `(A && x) || (A && B && !x)` becomes `(A && x) || (A && B)`.
    fn shrink(&self, d: &Dnf) -> Result<Dnf, ParseError> {
        let mut l: Dnf = d.clone();
        loop {
            let mut again = false;
            let mut sets: Vec<HashSet<String>> = l
                .iter()
                .map(|c| c.iter().map(Self::key).collect())
                .collect();
            for i in 0..l.len() {
                for j in 0..l.len() {
                    if i == j || l[i].len() > l[j].len() {
                        continue;
                    }
                    let mut flip: Option<String> = None;
                    let mut ok = true;
                    for lit in &l[i] {
                        if sets[j].contains(&Self::key(lit)) {
                            continue;
                        }
                        let nk = Self::key(&Self::neg(lit));
                        if flip.is_none() && sets[j].contains(&nk) {
                            flip = Some(nk);
                        } else {
                            ok = false;
                            break;
                        }
                    }
                    if let (true, Some(fl)) = (ok, flip) {
                        l[j].retain(|l2| Self::key(l2) != fl);
                        sets[j].remove(&fl);
                        again = true;
                    }
                }
            }
            if !again {
                return Ok(l);
            }
            l = self.simp(&l)?;
        }
    }
}

/// A parameter may be aliased to a caller temp only if the body can never
/// write it, directly or through another call.
fn param_safety(body: &[Tok], ps: &[String]) -> HashMap<String, bool> {
    let mut safe: HashMap<String, bool> = HashMap::new();
    let mut inside: HashSet<usize> = HashSet::new();
    let mut st: Vec<bool> = vec![];
    let mut cd: i64 = 0;
    for (i, t) in body.iter().enumerate() {
        let v = t.v.as_str();
        if v == "(" {
            let call = i > 0
                && body[i - 1]
                    .v
                    .chars()
                    .next()
                    .map(|c| c.is_ascii_alphabetic() || c == '_')
                    .unwrap_or(false)
                && !matches!(body[i - 1].v.as_str(), "if" | "while" | "for");
            st.push(call);
            if call {
                cd += 1;
            }
        } else if v == ")" {
            if st.pop().unwrap_or(false) {
                cd -= 1;
            }
        } else if cd > 0 {
            inside.insert(i);
        }
    }
    for nm in ps {
        let mut w = false;
        for (i, t) in body.iter().enumerate() {
            if &t.v != nm {
                continue;
            }
            let nx = body.get(i + 1).map(|x| x.v.as_str());
            let pv = i
                .checked_sub(1)
                .and_then(|j| body.get(j))
                .map(|x| x.v.as_str());
            if inside.contains(&i)
                || nx
                    .map(|n| matches!(n, "=" | "++" | "--" | "+=" | "-=" | "*=" | "/=" | "%="))
                    .unwrap_or(false)
                || pv == Some("++")
                || pv == Some("--")
            {
                w = true;
            }
        }
        safe.insert(nm.clone(), !w);
    }
    safe
}

/// The tick compiler entry point: tokenize the standard library and the
/// source, parse function definitions and global statements, then inline
/// `main` into assembly text.
pub fn ccomp(src: &str, lib: &str, fold_cap: i64) -> R<String> {
    let mut cc = Cc::new(fold_cap);
    let mut t = cc.tok(lib, "stdlib")?;
    t.extend(cc.tok(src, "main")?);
    let gen = cc.gen.join("\n");
    t.extend(cc.tok(&gen, "display")?);
    cc.t = t;
    while cc.p < cc.t.len() {
        let ty = cc.pk().map(|s| s.to_string()).unwrap_or_default();
        if ty != "int" && ty != "void" {
            return Err(TickErr(ParseError("expected int or void".into())));
        }
        if cc.t.get(cc.p + 2).map(|x| x.v.as_str()) == Some("(") {
            // function definition
            cc.p += 1;
            let n = cc.nx().unwrap_or_default();
            cc.p += 1; // '('
            let mut ps: Vec<String> = vec![];
            if cc.pk() == Some("void") {
                cc.p += 1;
            }
            while !cc.is(")") {
                cc.ex("int")?;
                ps.push(cc.nx().unwrap_or_default());
                cc.is(",");
            }
            let s = cc.p;
            let mut d = 0i64;
            loop {
                let v = cc
                    .nx()
                    .ok_or_else(|| TickErr(ParseError("unbalanced {".into())))?;
                if v == "{" {
                    d += 1;
                }
                if v == "}" {
                    d -= 1;
                }
                if d == 0 {
                    break;
                }
            }
            let body: Vec<Tok> = cc.t[s..cc.p].to_vec();
            let safe = param_safety(&body, &ps);
            cc.fns.insert(n, Cfn { ps, body, safe });
        } else {
            if ty == "void" {
                return Err(TickErr(ParseError("void variable".into())));
            }
            cc.stmt()?;
        }
    }
    if !cc.fns.contains_key("main") {
        return Err(TickErr(ParseError("no main() function".into())));
    }
    cc.callv("main", &[])?;
    let mut out: Vec<String> = cc.hdr.clone();
    out.extend(cc.a.clone());
    out.push("halt".to_string());
    Ok(out.join("\n"))
}
