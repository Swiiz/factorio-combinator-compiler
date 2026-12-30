//! Core intermediate representations.
//!
//! Three levels:
//!  1. `Program`  - the counter-machine assembly IR (what the C frontend emits
//!     and what the assembly parser produces). Instructions are `Op`s with
//!     resolved targets, plus the port declarations.
//!  2. `Bundle` / `BOp` / `Arm` - the "machine IR": the assembly scheduled into
//!     one-tick bundles. Each bundle is one machine tick: a set of parallel
//!     data operations plus branch arms that select the next bundle.
//!  3. `Comb` - the combinator network: decider combinators with decider
//!     conditions and outputs. This is what the blueprint encodes and what the
//!     exact simulator evaluates.

use std::collections::{BTreeMap, HashMap, HashSet};

// ---------------------------------------------------------------- signals ---

#[derive(Clone, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum SigType {
    Virtual,
    Item,
    Fluid,
    Recipe,
    Entity,
    SpaceLocation,
    AsteroidChunk,
}

impl SigType {
    pub fn as_str(&self) -> &'static str {
        match self {
            SigType::Virtual => "virtual",
            SigType::Item => "item",
            SigType::Fluid => "fluid",
            SigType::Recipe => "recipe",
            SigType::Entity => "entity",
            SigType::SpaceLocation => "space-location",
            SigType::AsteroidChunk => "asteroid-chunk",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct Signal {
    pub ty: SigType,
    pub name: String,
    pub quality: String,
}

impl Signal {
    pub fn new(ty: SigType, name: String) -> Signal {
        Signal {
            ty,
            name,
            quality: "normal".into(),
        }
    }
}

impl Signal {
    pub fn virtual_sig(name: &str) -> Signal {
        Signal {
            ty: SigType::Virtual,
            name: name.to_string(),
            quality: "normal".into(),
        }
    }
    pub fn each() -> Signal {
        Signal::virtual_sig("signal-each")
    }
    /// The key used in the simulator's wire maps. The game treats every
    /// quality of a signal as a different signal, so the key does too.
    pub fn key(&self) -> String {
        let mut key = format!(
            "{}:{}",
            match self.ty {
                SigType::Virtual => 'v',
                SigType::Item => 'i',
                SigType::Fluid => 'f',
                SigType::Recipe => 'r',
                SigType::Entity => 'e',
                SigType::SpaceLocation => 's',
                SigType::AsteroidChunk => 'a',
            },
            self.name
        );
        if self.quality != "normal" {
            key.push(':');
            key.push_str(&self.quality);
        }
        key
    }
}

/// Parse a signal name like `signal-A`, `iron-plate`, `recipe:iron-gear-wheel`.
pub fn parse_signal(s: &str) -> Signal {
    if let Some(r) = s.strip_prefix("recipe:") {
        Signal {
            ty: SigType::Recipe,
            name: r.to_string(),
            quality: "normal".into(),
        }
    } else if s.starts_with("signal-") {
        Signal {
            ty: SigType::Virtual,
            name: s.to_string(),
            quality: "normal".into(),
        }
    } else if let Some(r) = s.strip_prefix("fluid:") {
        Signal {
            ty: SigType::Fluid,
            name: r.to_string(),
            quality: "normal".into(),
        }
    } else {
        Signal {
            ty: SigType::Item,
            name: s.to_string(),
            quality: "normal".into(),
        }
    }
}

// ------------------------------------------------------------ assembly IR ---

#[derive(Clone, Debug)]
pub enum Op {
    Nop,
    Jmp(usize),
    /// jump if x == 0
    Jz(String, usize),
    /// jump if x != 0
    Jnz(String, usize),
    /// jump if pin signal > 0
    JPin(String, usize),
    JnPin(String, usize),
    /// jump when port > x (`gt`) or port < x
    Jgtv {
        x: String,
        t: usize,
        p: String,
    },
    Jltv {
        x: String,
        t: usize,
        p: String,
    },
    Inc(String),
    Dec(String),
    /// Add a positive constant to a variable (fused increment run).
    Add(String, i64),
    Halt,
    Tick(Vec<TickRule>),
}

#[derive(Clone, Debug)]
pub struct TickRule {
    /// true = set (flag to 1), false = clear (flag to 0)
    pub set: bool,
    /// Some(n): the rule ADDS n to the variable (tick `add` rule)
    pub add: Option<i64>,
    /// Some(n): the rule is a ROM entry writing constant n to x
    pub rom: Option<i64>,
    pub x: String,
    pub lits: Vec<Lit>,
}

/// ROM decoder grouping: guard key -> (guard literals, output rows).
pub type RomGuardMap = HashMap<String, (Vec<Lit>, Vec<(Signal, i64)>)>;

#[derive(Clone, Debug)]
pub struct Lit {
    pub x: Option<String>,
    pub pin: Option<String>,
    pub neg: bool,
    pub k: i64,
}

#[derive(Clone, Debug)]
pub struct OutPort {
    pub v: String,
    pub sig: String,
    /// device name (small-lamp, inserter, ...), None = plain wire output
    pub ent: Option<String>,
    pub wire: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenMd {
    Lamp,
    Rgb,
}

#[derive(Clone, Debug)]
pub struct Screen {
    pub name: String,
    pub w: usize,
    pub h: usize,
    pub md: ScreenMd,
    pub scale: i64,
    pub add: bool,
    pub pair: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Ports {
    pub ins: Vec<(String, String)>,
    pub outs: Vec<OutPort>,
    pub disp: Vec<(String, usize)>,
    pub screens: Vec<Screen>,
    pub panels: Vec<Vec<(String, String)>>,
    pub probe: bool,
    pub duo: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    C,
    Asm,
}

/// The counter-machine assembly program: the shared IR of both frontends.
impl Program {
    pub fn empty() -> Program {
        Program {
            order: vec![],
            ins: vec![],
            ports: Ports::default(),
            cregs: Default::default(),
            init: Default::default(),
            src_name: String::new(),
            keep_vars: vec![],
            bundles: vec![],
            machine: None,
            lanes: 1,
            mode_fast: true,
            layout: None,
        }
    }

    /// A cheap structural fingerprint for fixpoint detection.
    pub fn fingerprint(&self) -> u64 {
        let mut h: u64 = 1469598103934665603;
        let mix = |h: &mut u64, b: u8| {
            *h ^= b as u64;
            *h = h.wrapping_mul(1099511628211);
        };
        for v in &self.order {
            for b in v.as_bytes() {
                mix(&mut h, *b);
            }
            mix(&mut h, 0);
        }
        for op in &self.ins {
            let tag = match op {
                Op::Nop => 1u8,
                Op::Jmp(_) => 2,
                Op::Jz(..) => 3,
                Op::Jnz(..) => 4,
                Op::JPin(..) => 5,
                Op::JnPin(..) => 6,
                Op::Jgtv { .. } => 7,
                Op::Jltv { .. } => 8,
                Op::Inc(_) => 9,
                Op::Dec(_) => 10,
                Op::Add(..) => 13,
                Op::Halt => 11,
                Op::Tick(r) => {
                    let mut t = 12u8;
                    for _ in r {
                        t = t.wrapping_add(1);
                    }
                    t
                }
            };
            mix(&mut h, tag);
        }
        h
    }
}

#[derive(Clone, Debug)]
pub struct Program {
    /// variables in first-use order
    pub order: Vec<String>,
    pub ins: Vec<Op>,
    pub ports: Ports,
    /// registers whose value is baked into the constant combinator
    pub cregs: BTreeMap<String, i64>,
    /// `.var x = n` initial values (the start-up prologue), kept for the sim
    pub init: BTreeMap<String, i64>,
    /// source text for diagnostics ("" when parsed from asm directly)
    pub src_name: String,
    /// `.keep` variables (never dead-code eliminated)
    pub keep_vars: Vec<String>,
    // ---- machine stage (filled by bundle/codegen passes) ----
    pub bundles: Vec<Bundle>,
    pub machine: Option<Machine>,
    /// chosen lane count (lane_select)
    pub lanes: u32,
    /// chosen mode (mode_select)
    pub mode_fast: bool,
    /// wire layout result (wire_layout)
    pub layout: Option<Layout>,
}

#[derive(Clone, Debug, Default)]
pub struct Layout {
    /// entity positions (x, y) by entity number
    pub pos: Vec<(f64, f64)>,
    /// wire list (entity1, port1, entity2, port2)
    pub wires: Vec<(usize, i64, usize, i64)>,
}

// ------------------------------------------------------------ machine IR ---

/// One branch-condition atom inside a bundle guard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Atom {
    /// jz (z=true) / jnz (z=false) test on a variable
    Var { x: String, z: bool },
    /// jpin/jnpin test on an input port
    Pin { pin: String, hi: bool },
    /// jgtv/jltv: pin compared against a register or another port
    Cmp {
        gt: bool,
        hi: bool,
        x: String,
        p: String,
    },
}

#[derive(Clone, Debug)]
pub enum BOpKind {
    /// increment: `p[x] += step` (lane = parallel slot)
    P { step: i64, lane: u32 },
    /// decrement: `q[x] += 1`
    Q,
    /// tick rule: set/clear a flag, or add `step` to a value
    T {
        set: Option<bool>,
        step: Option<i64>,
    },
}

#[derive(Clone, Debug)]
pub struct BOp {
    pub k: BOpKind,
    pub x: String,
    /// branch guards accumulated on the path to this op
    pub g: Vec<Atom>,
    /// tick-rule literals
    pub lits: Vec<Lit>,
    pub lane: u32,
}

#[derive(Clone, Debug)]
pub struct Arm {
    pub g: Vec<Atom>,
    /// target bundle, or -1 for halt
    pub t: i32,
}

#[derive(Clone, Debug)]
pub struct Bundle {
    /// entry instruction index
    pub e: usize,
    pub ops: Vec<BOp>,
    pub arms: Vec<Arm>,
    /// transient: a fused inc-run was emitted (no further ops allowed)
    pub sealed: bool,
}

// ---------------------------------------------------------- network (combs) --

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Net {
    Red,
    Green,
    /// a third network: ROM decider outputs (red output ports, separate net)
    Rom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
}

impl CmpOp {
    pub fn as_str(&self) -> &'static str {
        match self {
            CmpOp::Eq => "=",
            CmpOp::Ne => "≠",
            CmpOp::Lt => "<",
            CmpOp::Gt => ">",
            CmpOp::Le => "≤",
            CmpOp::Ge => "≥",
        }
    }
}

#[derive(Clone, Debug)]
pub enum Operand {
    Sig(Signal, Net),
    Const(i64),
}

#[derive(Clone, Debug)]
pub struct Cond {
    pub left: Operand,
    pub op: CmpOp,
    pub right: Operand,
    /// true = starts a new OR group ("or" join); false = "and" within the group
    pub or: bool,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub sig: Signal,
    pub net: Option<Net>,
    pub copy: bool,
    pub k: i64,
}

#[derive(Clone, Debug)]
pub struct Comb {
    pub name: String,
    pub in_red: bool,
    pub in_green: bool,
    pub out: Net,
    pub conds: Vec<Cond>,
    pub rows: Vec<Row>,
    pub else_rows: Vec<Row>,
    pub rom: bool,
}

// ------------------------------------------------------------ compiled machine

/// Base of the internal select ids. They are negative so that no input value
/// (which shares the control wire with them) can ever be mistaken for one.
pub const ID_BASE: i64 = -2_000_000_000;

/// The complete compiled machine: bundles + combinator network + signal map.
#[derive(Clone, Debug)]
pub struct Machine {
    pub combs: Vec<Comb>,
    /// constant-combinator entries: (signal, value)
    pub dict: Vec<(Signal, i64)>,
    pub bundles: Vec<Bundle>,
    pub order: Vec<String>,
    pub px: HashMap<String, Signal>,
    pub qx: HashMap<String, Signal>,
    pub y: Signal,
    /// PC signals, one per bundle
    pub p: Vec<Signal>,
    /// the q halves of the PC pairs (single-combinator backend only)
    pub pcq: Vec<Signal>,
    /// signals of the constant registers compared against input ports
    pub xs: HashMap<String, Signal>,
    pub cregs: BTreeMap<String, i64>,
    /// variables held directly in one signal (`px`), with no q half
    pub single: HashSet<String>,
    /// signal value of one unit of a direct variable (the RGB screen scale)
    pub weight: HashMap<String, i64>,
    pub pins: HashMap<String, Signal>,
    pub rom_net: bool,
    pub outs: Vec<OutPort>,
    pub ports: Ports,
    /// combinator count of this machine (combs.len() + output devices)
    pub n_comb: usize,
}

impl Machine {
    pub fn var_value(&self, p: &HashMap<String, i64>, q: &HashMap<String, i64>, v: &str) -> i64 {
        p.get(v).copied().unwrap_or(0) - q.get(v).copied().unwrap_or(0)
    }
}

pub type SigSet = HashSet<String>;
