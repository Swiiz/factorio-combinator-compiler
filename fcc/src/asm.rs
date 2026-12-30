//! Assembly frontend: source text -> `Program` (counter-machine IR).
//!
//! Mirrors the reference `parse()`. The optimizer passes run afterwards.

use crate::ir::*;

#[derive(Debug)]
pub struct ParseError(pub String);
impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}
type PResult<T> = Result<T, ParseError>;

fn err<T>(ln: usize, msg: &str) -> PResult<T> {
    Err(ParseError(format!("line {}: {}", ln + 1, msg)))
}

const DEVS: &[&str] = &[
    "small-lamp",
    "inserter",
    "fast-inserter",
    "long-handed-inserter",
    "bulk-inserter",
    "stack-inserter",
    "display-panel",
];

/// Pending instruction: like `Op` but jump targets are still label names.
enum POp {
    Nop,
    Jmp(String),
    Jz(String, String),
    Jnz(String, String),
    JPin(String, String),
    JnPin(String, String),
    Jgtv(String, String, String),
    Jltv(String, String, String),
    Inc(String),
    Dec(String),
    Halt,
    Tick(Vec<TickRule>),
}

struct Builder {
    order: Vec<String>,
    seen: std::collections::HashSet<String>,
    vars: std::collections::BTreeMap<String, i64>,
    ins: Vec<POp>,
    labels: std::collections::HashMap<String, usize>,
    ports: Ports,
    keep: Vec<String>,
}

impl Builder {
    fn use_var(&mut self, n: &str) {
        if self.seen.insert(n.to_string()) {
            self.order.push(n.to_string());
        }
    }
}

/// Parse an assembly program. Returns the *unoptimized* IR (targets resolved,
/// prologue appended); optimization is the pass pipeline's job.
pub fn parse(src: &str) -> PResult<Program> {
    let mut b = Builder {
        order: vec![],
        seen: Default::default(),
        vars: Default::default(),
        ins: vec![],
        labels: Default::default(),
        ports: Ports::default(),
        keep: vec![],
    };
    let mut tick_rules: Option<Vec<TickRule>> = None;

    for (ln, raw) in src.lines().enumerate() {
        let s0 = match raw.find(';') {
            Some(i) => raw[..i].trim(),
            None => raw.trim(),
        };
        if let Some(rules) = tick_rules.as_mut() {
            if s0.is_empty() {
                continue;
            }
            if s0 == "endtick" {
                b.ins.push(POp::Tick(std::mem::take(rules)));
                tick_rules = None;
                continue;
            }
            let colon = s0.find(':').ok_or_else(|| {
                ParseError(format!("line {}: tick rule: set|clr x : literals", ln + 1))
            })?;
            let head = s0[..colon].trim();
            let litstr = &s0[colon + 1..];
            let hw: Vec<&str> = head.split_whitespace().collect();
            if hw.len() < 2 {
                return err(ln, "tick rule: set|clr x : literals");
            }
            let (kind, x) = (hw[0], hw[1]);
            let num = if hw.len() > 2 { hw[2] } else { "" };
            b.use_var(x);
            let mut lits = vec![];
            for q in litstr.split_whitespace() {
                let (neg, q) = if let Some(r) = q.strip_prefix('!') {
                    (true, r)
                } else {
                    (false, q)
                };
                if let Some(pin) = q.strip_prefix('@') {
                    let (nm, k) = match pin.split_once('>') {
                        Some((a, bb)) => (a, bb),
                        None => (pin, ""),
                    };
                    let kk: i64 = if k.is_empty() {
                        0
                    } else {
                        k.parse().map_err(|_| {
                            ParseError(format!("line {}: bad pin threshold", ln + 1))
                        })?
                    };
                    if !b.ports.ins.iter().any(|(n, _)| n == nm) {
                        return err(ln, &format!("unknown port {}", nm));
                    }
                    lits.push(Lit {
                        x: None,
                        pin: Some(nm.to_string()),
                        neg,
                        k: kk,
                    });
                } else {
                    b.use_var(q);
                    lits.push(Lit {
                        x: Some(q.to_string()),
                        pin: None,
                        neg,
                        k: 0,
                    });
                }
            }
            let rule = match kind {
                "set" => TickRule {
                    set: true,
                    add: None,
                    rom: None,
                    x: x.into(),
                    lits,
                },
                "clr" => TickRule {
                    set: false,
                    add: None,
                    rom: None,
                    x: x.into(),
                    lits,
                },
                "add" => TickRule {
                    set: false,
                    add: Some(num.parse().unwrap_or(0)),
                    rom: None,
                    x: x.into(),
                    lits,
                },
                "rom" => TickRule {
                    set: false,
                    add: None,
                    rom: Some(num.parse().unwrap_or(0)),
                    x: x.into(),
                    lits,
                },
                _ => return err(ln, "tick rule: set|clr|add|rom x : literals"),
            };
            rules.push(rule);
            continue;
        }
        let mut s = s0;
        // labels: "name:" or "name: stmt"
        loop {
            if let Some(colon) = s.find(':') {
                let head = &s[..colon];
                if !head.is_empty()
                    && head.chars().all(|c| c.is_alphanumeric() || c == '_')
                    && !head.chars().next().unwrap().is_ascii_digit()
                {
                    b.labels.insert(head.to_string(), b.ins.len());
                    s = s[colon + 1..].trim();
                    continue;
                }
            }
            break;
        }
        if s.is_empty() {
            continue;
        }
        let t: Vec<String> = s
            .replace(',', " ")
            .split_whitespace()
            .map(|x| x.to_string())
            .collect();
        let op = t[0].to_lowercase();
        match op.as_str() {
            ".keep" => {
                if t.len() != 2 {
                    return err(ln, ".keep name");
                }
                b.use_var(&t[1]);
                b.keep.push(t[1].clone());
            }
            ".in" => {
                if t.len() != 3 {
                    return err(ln, ".in name signal");
                }
                b.ports.ins.push((t[1].clone(), t[2].clone()));
            }
            ".disp" => {
                if t.len() != 3 {
                    return err(ln, ".disp name digits(1-8)");
                }
                let nn: usize = t[2].parse().unwrap_or(0);
                if !(1..=8).contains(&nn) {
                    return err(ln, ".disp name digits(1-8)");
                }
                for i in 0..nn {
                    for k in 0..10 {
                        b.use_var(&format!("{}_d{}_{}", t[1], i, k));
                    }
                }
                b.ports.disp.push((t[1].clone(), nn));
            }
            ".screen" => {
                if t.len() < 4 {
                    return err(ln, ".screen name W H [lamp|rgb] [scale] [add|pair]");
                }
                let name = t[1].clone();
                let w: usize = t[2].parse().unwrap_or(0);
                let h: usize = t[3].parse().unwrap_or(0);
                let mut md = ScreenMd::Lamp;
                let mut scale = 1i64;
                let mut add = false;
                let mut pair = false;
                for q in &t[4..] {
                    match q.as_str() {
                        "lamp" => md = ScreenMd::Lamp,
                        "rgb" => md = ScreenMd::Rgb,
                        "add" => add = true,
                        "pair" => pair = true,
                        other => {
                            if let Ok(v) = other.parse::<i64>() {
                                scale = v;
                            }
                        }
                    }
                }
                for y in 0..h {
                    for x in 0..w {
                        b.use_var(&format!("{}_{}_{}", name, x, y));
                    }
                }
                b.ports.screens.push(Screen {
                    name,
                    w,
                    h,
                    md,
                    scale,
                    add,
                    pair,
                });
            }
            ".panel" => {
                let mut g = vec![];
                for q in &t[1..] {
                    let (v, sig) = match q.split_once(':') {
                        Some((a, bb)) => (a.to_string(), bb.to_string()),
                        None => return err(ln, ".panel var:signal ..."),
                    };
                    b.use_var(&v);
                    g.push((v, sig));
                }
                b.ports.panels.push(g);
            }
            ".out" => {
                if t.len() < 3 || t.len() > 4 {
                    return err(ln, ".out var signal [device|wire]");
                }
                let ent = t.get(3).cloned();
                if let Some(e) = &ent {
                    if e != "wire" && !DEVS.contains(&e.as_str()) {
                        return err(
                            ln,
                            &format!("device must be wire or one of {}", DEVS.join(", ")),
                        );
                    }
                }
                let ent2 = ent.filter(|e| e != "wire");
                b.use_var(&t[1]);
                b.ports.outs.push(OutPort {
                    v: t[1].clone(),
                    sig: t[2].clone(),
                    ent: ent2,
                    // an output without a device is written to the circuit wire
                    wire: t.get(3).map(|e| e == "wire").unwrap_or(true),
                });
            }
            ".probe" => b.ports.probe = true,
            ".duo" => b.ports.duo = true,
            ".var" => {
                let mm: Vec<&str> = s.split_whitespace().collect();
                let name = mm.get(1).copied().unwrap_or("");
                let val = if let Some(eq) = s.find('=') {
                    s[eq + 1..].trim().parse::<i64>().map_err(|_| {
                        ParseError(format!("line {}: .var x = non-negative integer", ln + 1))
                    })?
                } else {
                    0
                };
                b.use_var(name);
                b.vars.insert(name.to_string(), val);
            }
            "jpin" | "jnpin" => {
                if t.len() != 3 {
                    return err(ln, &format!("{} port, L", op));
                }
                b.ins.push(if op == "jpin" {
                    POp::JPin(t[1].clone(), t[2].clone())
                } else {
                    POp::JnPin(t[1].clone(), t[2].clone())
                });
            }
            "jgtv" | "jltv" => {
                if t.len() != 4 {
                    return err(ln, &format!("{} x, L, port (jump when port >/< x)", op));
                }
                if !b.ports.ins.iter().any(|(n, _)| *n == t[1]) {
                    b.use_var(&t[1]);
                }
                b.ins.push(if op == "jgtv" {
                    POp::Jgtv(t[1].clone(), t[2].clone(), t[3].clone())
                } else {
                    POp::Jltv(t[1].clone(), t[2].clone(), t[3].clone())
                });
            }
            "inc" | "dec" => {
                if t.len() != 2 {
                    return err(ln, &format!("{} x", op));
                }
                b.use_var(&t[1]);
                b.ins.push(if op == "inc" {
                    POp::Inc(t[1].clone())
                } else {
                    POp::Dec(t[1].clone())
                });
            }
            "add" => {
                if t.len() != 3 {
                    return err(ln, "add x, non-negative integer");
                }
                b.use_var(&t[1]);
                let n: usize = t[2].parse().unwrap_or(0);
                for _ in 0..n {
                    b.ins.push(POp::Inc(t[1].clone()));
                }
            }
            "jmp" => {
                if t.len() != 2 {
                    return err(ln, "jmp L");
                }
                b.ins.push(POp::Jmp(t[1].clone()));
            }
            "jz" | "jnz" => {
                if t.len() != 3 {
                    return err(ln, &format!("{} x, L", op));
                }
                b.use_var(&t[1]);
                b.ins.push(if op == "jz" {
                    POp::Jz(t[1].clone(), t[2].clone())
                } else {
                    POp::Jnz(t[1].clone(), t[2].clone())
                });
            }
            "tick" => tick_rules = Some(vec![]),
            "halt" => b.ins.push(POp::Halt),
            "nop" => b.ins.push(POp::Nop),
            "ld" => {
                if t.len() != 3 {
                    return err(ln, "ld x, port");
                }
                b.use_var(&t[1]);
                expand_ld(&mut b, &t[1], &t[2]);
            }
            other => return err(ln, &format!("unknown {}", other)),
        }
    }
    if tick_rules.is_some() {
        return Err(ParseError("tick without endtick".into()));
    }

    // prologue: .var initial values become inc instructions at the top
    let mut prologue = vec![];
    for v in &b.order {
        let n = b.vars.get(v).copied().unwrap_or(0);
        for _ in 0..n {
            prologue.push(POp::Inc(v.clone()));
        }
    }
    // an input port is read-only: writing a variable of the same name used to panic in codegen
    for op in prologue.iter().chain(&b.ins) {
        if let POp::Inc(v) | POp::Dec(v) = op {
            if b.ports.ins.iter().any(|(n, _)| n == v) {
                return Err(ParseError(format!("'{v}' is an #in input and cannot be assigned; give your variable a different name")));
            }
        }
    }
    let shift = prologue.len();
    let all: Vec<POp> = prologue.into_iter().chain(b.ins).collect();
    let mut labels = b.labels.clone();
    for v in labels.values_mut() {
        *v += shift;
    }
    let n = all.len();
    if n == 0 {
        return Err(ParseError("empty program".into()));
    }
    // resolve targets
    let mut out: Vec<Op> = Vec::with_capacity(n);
    for cur in &all {
        let o = match cur {
            POp::Nop => Op::Nop,
            POp::Jmp(l) => Op::Jmp(res(&labels, l, n)?),
            POp::Jz(x, l) => Op::Jz(x.clone(), res(&labels, l, n)?),
            POp::Jnz(x, l) => Op::Jnz(x.clone(), res(&labels, l, n)?),
            POp::JPin(p, l) => Op::JPin(p.clone(), res(&labels, l, n)?),
            POp::JnPin(p, l) => Op::JnPin(p.clone(), res(&labels, l, n)?),
            POp::Jgtv(x, l, p) => Op::Jgtv {
                x: x.clone(),
                t: res(&labels, l, n)?,
                p: p.clone(),
            },
            POp::Jltv(x, l, p) => Op::Jltv {
                x: x.clone(),
                t: res(&labels, l, n)?,
                p: p.clone(),
            },
            POp::Inc(x) => Op::Inc(x.clone()),
            POp::Dec(x) => Op::Dec(x.clone()),
            POp::Halt => Op::Halt,
            POp::Tick(r) => Op::Tick(r.clone()),
        };
        out.push(o);
    }
    Ok(Program {
        order: b.order,
        ins: out,
        ports: b.ports,
        cregs: Default::default(),
        init: b.vars,
        src_name: String::new(),
        keep_vars: b.keep,
        bundles: vec![],
        machine: None,
        lanes: 1,
        mode_fast: true,
        layout: None,
    })
}

fn res(labels: &std::collections::HashMap<String, usize>, l: &str, n: usize) -> PResult<usize> {
    if l == "halt" {
        return Ok(n);
    }
    match labels.get(l) {
        Some(v) => Ok(*v),
        None => Err(ParseError(format!("unknown label {}", l))),
    }
}

/// `ld x, port` expansion (reference: 13 instructions, counts x to match the port).
fn expand_ld(b: &mut Builder, x: &str, port: &str) {
    let f = format!("{}_chg", x);
    b.use_var(&f);
    let u = format!("__ld{}_", b.ins.len());
    // nop (skipped when entering); the entry point is u+"L"
    b.ins.push(POp::Nop); // placeholder, replaced by the loop below
    b.ins.pop();
    // layout: (0) nop  (1) jgtv x,u"A,port  (2) jltv x,u"B,port  (3) jmp u"D
    //         (4..7) A: inc x; inc f; nop; jmp u"L
    //         (8..11) B: dec x; inc f; nop; jmp u"L
    //         (12) D
    b.ins.push(POp::Nop);
    b.ins.push(POp::Jgtv(
        x.to_string(),
        format!("{}A", u),
        port.to_string(),
    ));
    b.ins.push(POp::Jltv(
        x.to_string(),
        format!("{}B", u),
        port.to_string(),
    ));
    b.ins.push(POp::Jmp(format!("{}D", u)));
    b.ins.push(POp::Inc(x.to_string()));
    b.ins.push(POp::Inc(f.clone()));
    b.ins.push(POp::Nop);
    b.ins.push(POp::Jmp(format!("{}L", u)));
    b.ins.push(POp::Dec(x.to_string()));
    b.ins.push(POp::Inc(f));
    b.ins.push(POp::Nop);
    b.ins.push(POp::Jmp(format!("{}L", u)));
    b.labels.insert(format!("{}L", u), b.ins.len() - 12 + 1);
    b.labels.insert(format!("{}A", u), b.ins.len() - 12 + 4);
    b.labels.insert(format!("{}B", u), b.ins.len() - 12 + 8);
    b.labels.insert(format!("{}D", u), b.ins.len() - 12 + 12);
}
