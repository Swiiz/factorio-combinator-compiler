//! The compilation pipeline: source text -> Program -> Machine -> Blueprint.

use crate::blueprint::{self, Blueprint};
use crate::codegen::Mode;
use crate::ir::{Lang, Machine, Program};
use crate::pass::{PassCtx, PassManager};
use crate::passes::{build_machine, registry};

#[derive(Clone, Debug)]
pub struct CompileOpts {
    pub lang: Lang,
    pub lanes: u32,
    pub mode: Mode,
    pub pack: bool,
    pub qualities: bool,
    pub matching: bool,
    /// signal budget (0 = unlimited)
    pub budget: usize,
    /// Compile the whole state machine into ONE decider (the default). Set to
    /// `false` for the multi-combinator backend, which spends more deciders to
    /// use fewer signals and can run several lanes per tick.
    ///
    /// If a program cannot be expressed by the single-combinator backend, the
    /// multi-combinator backend is used and `stats["single.fallback"]` says why.
    pub single: bool,
    /// emit a concrete, numbers-rich description of every compilation step
    pub verbose: bool,
    /// progress reporter for the loading bar
    pub progress: Option<crate::pass::Progress>,
    pub disabled: std::collections::HashSet<String>,
    pub fold_cap: i64,
    /// compile ROM lookups into batched runtime decoders (optimized, fewer combs).
    /// When disabled, each ROM rule gets its own separate decoder comb.
    pub rom_runtime: bool,
}

impl Default for CompileOpts {
    fn default() -> Self {
        CompileOpts {
            lang: Lang::C,
            lanes: 1,
            mode: Mode::Fast,
            pack: true,
            qualities: false,
            matching: true,
            budget: 0,
            single: true,
            verbose: false,
            progress: None,
            disabled: std::collections::HashSet::new(),
            fold_cap: 100000,
            rom_runtime: true,
        }
    }
}

/// Build the pipeline context shared by both entry points.
fn make_ctx(opts: &CompileOpts) -> PassCtx {
    let mut ctx = PassCtx::new();
    ctx.lanes = opts.lanes.max(1);
    ctx.mode = opts.mode;
    ctx.pack = opts.pack;
    ctx.qualities = opts.qualities;
    ctx.matching = opts.matching;
    ctx.disabled = opts.disabled.clone();
    ctx.fold_cap = opts.fold_cap;
    ctx.budget = opts.budget;
    ctx.single = opts.single;
    if let Some(p) = &opts.progress {
        ctx.set_progress(p.clone());
    }
    ctx.verbose = opts.verbose;
    ctx.rom_runtime = opts.rom_runtime;
    // single mode implies one lane and no run fusion
    if opts.single {
        ctx.lanes = 1;
    }
    ctx
}

pub struct Compiled {
    pub program: Program,
    pub machine: Machine,
    pub asm: String,
    pub blueprint: Blueprint,
    pub stats: std::collections::BTreeMap<String, String>,
    pub log: Vec<(String, String)>,
    /// one verbose event per pass run (only populated when `opts.verbose`)
    pub verbose_events: Vec<crate::pass::VerboseEvent>,
}

/// Compile source code into a blueprint machine. If compilation fails with a
/// "too many signals" error, automatically retry with quality variants enabled
/// (which widen the signal pool 5x) so complex programs can compile without
/// the user needing to opt in manually.
pub fn compile_source(src: &str, opts: &CompileOpts) -> Result<Compiled, String> {
    let result = compile_source_inner(src, opts);
    // Auto-enable quality variants on "too many signals" errors so that
    // complex programs compile without the user needing --qualities. (The
    // single-combinator pass does the same for its own stricter limit.)
    let result = match result {
        Err(e) if !opts.qualities && e.contains("too many signals") => {
            let mut wider = opts.clone();
            wider.qualities = true;
            compile_source_inner(src, &wider).map(|mut c| {
                c.stats.insert("qualities.auto".into(), "yes".into());
                c
            })
        }
        other => other,
    };
    check_budget(result?, opts.budget)
}

/// Enforce `CompileOpts::budget`, the maximum number of signals a build may use.
fn check_budget(compiled: Compiled, budget: usize) -> Result<Compiled, String> {
    let used = compiled.machine.dict.len();
    if budget != 0 && used > budget {
        return Err(format!(
            "signal budget exceeded: the program needs {used} signals, the budget is {budget}"
        ));
    }
    Ok(compiled)
}

fn compile_source_inner(src: &str, opts: &CompileOpts) -> Result<Compiled, String> {
    let mut ctx = make_ctx(opts);
    ctx.source = Some((src.to_string(), opts.lang));
    let mut prog = Program::empty();
    let mgr = PassManager::new(registry());
    mgr.install_plan(&mut ctx);
    mgr.run_tier0(&mut prog, &mut ctx, 24);
    if prog.ins.is_empty() {
        return Err(prog_err(&ctx));
    }
    // tiers 1..5 here; tier 6 (wire layout) needs the finished machine and is
    // driven below, so every step of the plan runs exactly once
    mgr.run_late_tiers_upto(&mut prog, &mut ctx, 5);
    let machine = match prog.machine.clone() {
        Some(m) => m,
        None => match build_machine(&prog, &ctx) {
            Ok(m) => m,
            Err(e) => return Err(format!("{}: {}", prog_err(&ctx), e)),
        },
    };
    prog.machine = Some(machine.clone());
    prog.lanes = ctx.lanes.max(1);
    // wire layout needs the machine
    for pass in &mgr.passes {
        if pass.tier() >= 6 && pass.should_run(&ctx) {
            let idx = mgr.plan_index(pass.name()).unwrap_or(ctx.step);
            ctx.stage(
                idx,
                PassManager::label(pass.name()),
                PassManager::items_for(pass.name(), &prog, &ctx),
            );
            pass.run(&mut prog, &mut ctx);
            ctx.end_step();
        }
    }
    ctx.report(1.0, "Done");
    let layout = prog.layout.clone().unwrap_or_default();
    let bp = blueprint::build(&machine, &layout, &ctx);
    let asm = crate::asmfmt::format(&prog);
    Ok(Compiled {
        program: prog,
        machine,
        asm,
        blueprint: bp,
        stats: ctx.stats,
        log: ctx.log,
        verbose_events: ctx.verbose_events,
    })
}

/// Compile with a permuted pass order (used by the conformance test): the
/// passes in `order` run in that order; unlisted passes keep their relative
/// order at the end.
pub fn compile_source_ordered(
    src: &str,
    opts: &CompileOpts,
    order: &[&str],
) -> Result<Compiled, String> {
    let mut chosen: Vec<Box<dyn crate::pass::Pass>> = vec![];
    for name in order {
        let full = registry();
        if let Some(p) = full.into_iter().find(|p| p.name() == *name) {
            chosen.push(p);
        }
    }
    let names: Vec<&str> = chosen.iter().map(|p| p.name()).collect();
    for p in registry() {
        if !names.contains(&p.name()) {
            chosen.push(p);
        }
    }
    let mut ctx = make_ctx(opts);
    ctx.source = Some((src.to_string(), opts.lang));
    let mut prog = Program::empty();
    let mgr = PassManager::new(chosen);
    mgr.run_tier0(&mut prog, &mut ctx, 24);
    if prog.ins.is_empty() {
        return Err(prog_err(&ctx));
    }
    mgr.run_late_tiers(&mut prog, &mut ctx);
    let machine = match prog.machine.clone() {
        Some(m) => m,
        None => build_machine(&prog, &ctx)?,
    };
    prog.machine = Some(machine.clone());
    let layout = prog.layout.clone().unwrap_or_default();
    let bp = blueprint::build(&machine, &layout, &ctx);
    let asm = crate::asmfmt::format(&prog);
    Ok(Compiled {
        program: prog,
        machine,
        asm,
        blueprint: bp,
        stats: ctx.stats,
        log: ctx.log,
        verbose_events: ctx.verbose_events,
    })
}

fn prog_err(ctx: &PassCtx) -> String {
    for (_, m) in &ctx.log {
        if let Some(e) = m.strip_prefix("error: ") {
            return e.to_string();
        }
    }
    "compilation produced no program".into()
}

/// Compile a pre-parsed Program (used by the conformance tests).
pub fn compile_program(prog: &Program, opts: &CompileOpts) -> Result<Compiled, String> {
    let mut ctx = PassCtx::new();
    ctx.lanes = opts.lanes.max(1);
    ctx.mode = opts.mode;
    ctx.pack = opts.pack;
    ctx.qualities = opts.qualities;
    ctx.matching = opts.matching;
    ctx.disabled = opts.disabled.clone();
    ctx.fold_cap = opts.fold_cap;
    ctx.verbose = opts.verbose;
    ctx.rom_runtime = opts.rom_runtime;
    ctx.budget = opts.budget;
    ctx.single = opts.single;
    if opts.single {
        ctx.lanes = 1;
    }
    let mut prog = prog.clone();
    let mgr = PassManager::new(registry());
    mgr.run_tier0(&mut prog, &mut ctx, 24);
    if prog.ins.is_empty() {
        return Err("empty program".into());
    }
    mgr.run_late_tiers(&mut prog, &mut ctx);
    let machine = match prog.machine.clone() {
        Some(m) => m,
        None => build_machine(&prog, &ctx)?,
    };
    prog.machine = Some(machine.clone());
    let layout = prog.layout.clone().unwrap_or_default();
    let bp = blueprint::build(&machine, &layout, &ctx);
    let asm = crate::asmfmt::format(&prog);
    Ok(Compiled {
        program: prog,
        machine,
        asm,
        blueprint: bp,
        stats: ctx.stats,
        log: ctx.log,
        verbose_events: ctx.verbose_events,
    })
}
