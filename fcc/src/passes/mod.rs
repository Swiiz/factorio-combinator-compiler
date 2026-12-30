//! The pluggable optimisation passes. Every pass has a `should_run` gate;
//! all communication goes through `Program` and `PassCtx`.

pub mod bundle;
pub mod const_prop;
pub mod const_regs;
pub mod dce;
pub mod jump_thread;
pub mod lane_select;
pub mod mode_select;
pub mod parse;
pub mod peephole;
pub mod rom_compress;
pub mod single;
pub mod wire_layout;

use crate::codegen::{self, CodegenOpts};
use crate::pass::Pass;
use crate::pass::PassCtx;

/// Re-index instruction targets after removal (shared by asm-tier passes).
pub fn reindex(prog: &mut Program, removed: &[bool]) {
    let n = prog.ins.len();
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
        let x = prog.ins[i].clone();
        let x = match x {
            crate::ir::Op::Jmp(t) => crate::ir::Op::Jmp(fix(t)),
            crate::ir::Op::Jz(v, t) => crate::ir::Op::Jz(v, fix(t)),
            crate::ir::Op::Jnz(v, t) => crate::ir::Op::Jnz(v, fix(t)),
            crate::ir::Op::JPin(p, t) => crate::ir::Op::JPin(p, fix(t)),
            crate::ir::Op::JnPin(p, t) => crate::ir::Op::JnPin(p, fix(t)),
            crate::ir::Op::Jgtv { x, t, p } => crate::ir::Op::Jgtv { x, t: fix(t), p },
            crate::ir::Op::Jltv { x, t, p } => crate::ir::Op::Jltv { x, t: fix(t), p },
            other => other,
        };
        out.push(x);
    }
    prog.ins = out;
}

use crate::ir::Program;

/// Trim the variable order to the variables the final instruction stream
/// actually uses (the reference's `used` set): tick-rule variables, the
/// operands of inc/dec/branches (excluding constant registers and ports),
/// outputs, display digits and screen pixels.
pub fn trim_order(prog: &mut Program) {
    let mut used: std::collections::HashSet<String> = std::collections::HashSet::new();
    for op in &prog.ins {
        match op {
            crate::ir::Op::Tick(rules) => {
                for r in rules {
                    used.insert(r.x.clone());
                    for l in &r.lits {
                        if let Some(x) = &l.x {
                            used.insert(x.clone());
                        }
                    }
                }
            }
            crate::ir::Op::Inc(v)
            | crate::ir::Op::Dec(v)
            | crate::ir::Op::Add(v, _)
            | crate::ir::Op::Jz(v, _)
            | crate::ir::Op::Jnz(v, _)
            | crate::ir::Op::Jgtv { x: v, .. }
            | crate::ir::Op::Jltv { x: v, .. }
                if !prog.cregs.contains_key(v) && !prog.ports.ins.iter().any(|(n, _)| n == v) =>
            {
                used.insert(v.clone());
            }
            _ => {}
        }
    }
    for o in &prog.ports.outs {
        used.insert(o.v.clone());
    }
    for (nm, nn) in &prog.ports.disp {
        for i in 0..*nn {
            for k in 0..10 {
                used.insert(format!("{}_d{}_{}", nm, i, k));
            }
        }
    }
    for sc in &prog.ports.screens {
        for y in 0..sc.h {
            for x in 0..sc.w {
                used.insert(format!("{}_{}_{}", sc.name, x, y));
            }
        }
    }
    prog.order.retain(|v| used.contains(v));
}

/// Build the machine from the current bundles.
pub fn build_machine(prog: &Program, ctx: &PassCtx) -> Result<crate::ir::Machine, String> {
    codegen::compile_machine(
        prog,
        &prog.bundles,
        &CodegenOpts {
            lanes: ctx.lanes,
            mode: ctx.mode,
            pack: ctx.pack,
            qualities: ctx.qualities,
            matching: ctx.matching,
            rom_runtime: ctx.rom_runtime,
        },
    )
}

/// Size of a machine, used by passes to accept only improvements.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Metrics {
    pub combs: usize,
    pub conds: usize,
    pub bundles: usize,
    pub signals: usize,
}

pub fn machine_metrics(m: &crate::ir::Machine) -> Metrics {
    Metrics {
        combs: m.combs.len(),
        conds: m.combs.iter().map(|c| c.conds.len()).sum(),
        bundles: m.bundles.len(),
        signals: m.dict.len(),
    }
}

/// Register every pass in the default order.
pub fn registry() -> Vec<Box<dyn Pass>> {
    vec![
        Box::new(parse::ParsePass::default()),
        Box::new(const_prop::ConstPropPass),
        Box::new(const_regs::ConstRegsPass),
        Box::new(dce::DcePass),
        Box::new(peephole::PeepholePass),
        Box::new(jump_thread::JumpThreadPass),
        Box::new(bundle::BundlePass),
        Box::new(single::SinglePass),
        Box::new(rom_compress::RomCompressPass::default()),
        Box::new(lane_select::LaneSelectPass),
        Box::new(mode_select::ModeSelectPass),
        Box::new(wire_layout::WireLayoutPass),
    ]
}
