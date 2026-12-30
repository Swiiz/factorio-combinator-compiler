//! `fci` - the Factorio Combinator Inc. compiler CLI.
//!
//! `clap` parses the arguments, `indicatif` drives the loading bar, and all
//! compilation work is delegated to the `fcc` library, which has no terminal
//! dependencies and therefore also runs under wasm.

use clap::{Args, Parser, Subcommand, ValueEnum};
use fcc::codegen::Mode;
use fcc::ir::Lang;
use fcc::pass::{Phase, Progress, VerboseMetric};
use fcc::pipeline::{compile_source, CompileOpts, Compiled};
use indicatif::{ProgressBar, ProgressDrawTarget, ProgressStyle};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

// ------------------------------------------------------------------ options --

/// Language of the source file.
#[derive(Clone, Copy, Debug, Default, ValueEnum)]
enum LangArg {
    /// C source
    #[default]
    C,
    /// Factorio assembly
    Asm,
}

impl From<LangArg> for Lang {
    fn from(l: LangArg) -> Lang {
        match l {
            LangArg::C => Lang::C,
            LangArg::Asm => Lang::Asm,
        }
    }
}

/// Code generation strategy.
#[derive(Clone, Copy, Debug, Default, ValueEnum)]
enum ModeArg {
    /// Fewer combinators, assumes the fast interpreter semantics
    #[default]
    Fast,
    /// Conservative semantics
    Safe,
}

impl From<ModeArg> for Mode {
    fn from(m: ModeArg) -> Mode {
        match m {
            ModeArg::Fast => Mode::Fast,
            ModeArg::Safe => Mode::Safe,
        }
    }
}

// ------------------------------------------------------------------ commands --

/// `fci` - Factorio Combinator Inc.: a compiler from C/assembly to Factorio
/// 2.1 combinator blueprints.
#[derive(Parser)]
#[command(name = "fci")]
#[command(version)]
#[command(about = "Compile C/assembly source into Factorio 2.1 combinator blueprints")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Compile source code into a blueprint
    Compile(CompileArgs),
    /// Benchmark: run minimised automaton analysis
    Bench(BenchArgs),
    /// Simulate: run the compiled machine for N ticks and compare fast vs net
    Sim(SimArgs),
    /// Dump: print all combinators and bundles
    Dump(DumpArgs),
}

/// Options shared by every command that reads and compiles a source file.
#[derive(Args)]
struct SourceArgs {
    /// Source file to compile
    file: String,

    /// Language of the source
    #[arg(long, value_enum, default_value_t = LangArg::C)]
    lang: LangArg,

    /// Number of lanes (more than 1 implies --multi)
    #[arg(long, default_value_t = 1)]
    lanes: u32,

    /// Use the multi-combinator backend: optimised for in-game speed and
    /// signal count. The default is ONE decider for the whole state machine
    #[arg(long)]
    multi: bool,

    /// Compile into ONE decider (the default; kept for existing scripts)
    #[arg(long, conflicts_with = "multi")]
    single: bool,
}

impl SourceArgs {
    fn apply(&self, opts: &mut CompileOpts) {
        opts.lang = self.lang.into();
        opts.lanes = self.lanes;
        opts.single = self.single || !(self.multi || self.lanes > 1);
    }

    fn read(&self) -> Result<String, String> {
        std::fs::read_to_string(&self.file).map_err(|e| format!("cannot read {}: {}", self.file, e))
    }
}

#[derive(Args)]
struct CompileArgs {
    #[command(flatten)]
    src: SourceArgs,

    /// Signal budget (0 = unlimited)
    #[arg(long, default_value_t = 0)]
    budget: usize,

    /// Code generation strategy of the multi-combinator backend (`safe`
    /// implies --multi)
    #[arg(long, value_enum, default_value_t = ModeArg::Fast)]
    mode: ModeArg,

    /// Disable PC packing (implies --multi)
    #[arg(long)]
    no_pack: bool,

    /// Enable quality variants (widen the signal pool 5x)
    #[arg(long)]
    qualities: bool,

    /// Use greedy packing instead of maximum matching (implies --multi)
    #[arg(long)]
    greedy_pack: bool,

    /// Disable runtime ROM decoding
    #[arg(long)]
    no_rom_runtime: bool,

    /// Emit a verbose compilation report
    #[arg(long)]
    verbose: bool,

    /// Disable the loading bar
    #[arg(short = 'q', long)]
    quiet: bool,

    /// Dump the generated assembly to stdout
    #[arg(long)]
    dump_asm: bool,

    /// Disable a specific pass (repeatable; `--no-<pass>` works too)
    #[arg(long = "no-pass", value_name = "PASS")]
    no_pass: Vec<String>,

    /// Write the blueprint to this file instead of stdout
    #[arg(short = 'o', long)]
    out: Option<PathBuf>,
}

#[derive(Args)]
struct BenchArgs {
    #[command(flatten)]
    src: SourceArgs,
}

#[derive(Args)]
struct SimArgs {
    #[command(flatten)]
    src: SourceArgs,

    /// Number of ticks to simulate
    #[arg(long, default_value_t = 30)]
    ticks: usize,
}

#[derive(Args)]
struct DumpArgs {
    #[command(flatten)]
    src: SourceArgs,
}

// --------------------------------------------------------------------- main --

fn main() -> std::process::ExitCode {
    // `--no-<pass>` is a dynamic flag clap cannot declare, so it is extracted
    // before parsing. Only names of registered passes are taken: real flags
    // such as `--no-pack` and `--no-rom-runtime` stay with clap.
    let (argv, extra_no_pass) = extract_no_pass(std::env::args().collect());
    let mut cli = Cli::parse_from(argv);
    if let Commands::Compile(a) = &mut cli.command {
        a.no_pass.extend(extra_no_pass);
    }
    match run(cli) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("fci: {}", e);
            std::process::ExitCode::FAILURE
        }
    }
}

/// Split `--no-<pass>` flags out of the argument vector. `argv[0]` is kept so
/// clap still sees the program name.
fn extract_no_pass(mut argv: Vec<String>) -> (Vec<String>, Vec<String>) {
    if argv.is_empty() {
        argv.push("fci".into());
    }
    let mut kept = vec![argv.remove(0)];
    let mut no_pass = vec![];
    for a in argv {
        match a.strip_prefix("--no-") {
            Some(name) if fcc::pass::DEFAULT_ORDER.contains(&name) => {
                no_pass.push(name.to_string());
            }
            _ => kept.push(a),
        }
    }
    (kept, no_pass)
}

fn run(cli: Cli) -> Result<(), String> {
    match cli.command {
        Commands::Compile(a) => cmd_compile(a),
        Commands::Bench(a) => cmd_bench(a),
        Commands::Sim(a) => cmd_sim(a),
        Commands::Dump(a) => cmd_dump(a),
    }
}

// ------------------------------------------------------------------ compile --

fn cmd_compile(a: CompileArgs) -> Result<(), String> {
    let src = a.src.read()?;
    let mut opts = CompileOpts::default();
    a.src.apply(&mut opts);
    // these flags only mean something to the multi-combinator backend
    if !a.src.single && (matches!(a.mode, ModeArg::Safe) || a.no_pack || a.greedy_pack) {
        opts.single = false;
    }
    opts.budget = a.budget;
    opts.mode = a.mode.into();
    opts.pack = !a.no_pack;
    opts.qualities = a.qualities;
    opts.matching = !a.greedy_pack;
    opts.rom_runtime = !a.no_rom_runtime;
    opts.verbose = a.verbose;
    opts.disabled = a.no_pass.into_iter().collect();

    let t0 = Instant::now();
    let compiled = compile_with_bar(&src, &opts, a.quiet)?;
    let ms = t0.elapsed().as_millis();

    if a.verbose && !a.quiet {
        print_verbose_report(&compiled);
    }

    if let Some(why) = compiled.stats.get("single.fallback") {
        eprintln!("fci: note: used the multi-combinator backend instead: {why}");
    }
    if compiled.stats.contains_key("qualities.auto") {
        eprintln!("fci: note: quality signal variants were enabled so the program fits");
    }
    let machine = &compiled.machine;
    let roms = machine.combs.iter().filter(|c| c.rom).count();
    let deciders = machine.combs.len().saturating_sub(roms);
    eprintln!(
        "compiled {}: {} decider{}, {} ROM decider{}, {} bundles, {} signals ({} ms)",
        a.src.file,
        deciders,
        if deciders == 1 { "" } else { "s" },
        roms,
        if roms == 1 { "" } else { "s" },
        machine.bundles.len(),
        machine.dict.len(),
        ms
    );
    if a.dump_asm {
        println!("--- assembly ---\n{}", compiled.asm);
    }
    let bp = compiled.blueprint.encode();
    match a.out {
        Some(path) => {
            std::fs::write(&path, &bp)
                .map_err(|e| format!("cannot write {}: {}", path.display(), e))?;
            eprintln!(
                "blueprint ({} bytes) written to {}",
                bp.len(),
                path.display()
            );
        }
        None => println!("{}", bp),
    }
    Ok(())
}

// -------------------------------------------------------------------- bench --

fn cmd_bench(a: BenchArgs) -> Result<(), String> {
    let src = a.src.read()?;
    let mut opts = CompileOpts::default();
    a.src.apply(&mut opts);
    // The bench report owns stdout; the loading bar would only interleave.
    let compiled = compile_with_bar(&src, &opts, true)?;

    let pins: std::collections::HashMap<String, i64> = compiled
        .machine
        .ports
        .ins
        .iter()
        .map(|(k, _)| (k.clone(), 0))
        .collect();
    let min = fcc::sim::minimize(&compiled.machine, pins.clone(), 20000);
    let run = fcc::sim::fast_run(&compiled.machine, pins.clone(), 1_000_000);
    let roms = compiled.machine.combs.iter().filter(|c| c.rom).count();
    let deciders = compiled.machine.combs.len().saturating_sub(roms);
    println!(
        "bench {}: {} decider{}, {} bundles, {} signals",
        a.src.file,
        deciders,
        if deciders == 1 { "" } else { "s" },
        compiled.machine.bundles.len(),
        compiled.machine.dict.len(),
    );
    println!(
        "  states (minimised automaton): {} classes, period: {}",
        min.n_states,
        min.period
            .map(|p| p.to_string())
            .unwrap_or_else(|| "none".into())
    );
    let pe = fcc::sim::period_exact(&compiled.machine, pins.clone(), 1_000_000);
    println!("  period_exact: {:?}", pe);
    println!("  min transitions: {}", min.trans.len());
    println!(
        "  simulation: {} steps, halted: {}",
        run.steps,
        if run.halted {
            "yes"
        } else {
            "no (still running)"
        }
    );
    let vals: Vec<String> = compiled
        .machine
        .order
        .iter()
        .map(|v| {
            format!(
                "{}={}",
                v,
                run.p.get(v).copied().unwrap_or(0) - run.q.get(v).copied().unwrap_or(0)
            )
        })
        .collect();
    println!("  final values: {}", vals.join(", "));
    let dict: Vec<String> = compiled
        .machine
        .dict
        .iter()
        .map(|(s, v)| format!("{}({:?})={}", s.name, s.ty, v))
        .collect();
    println!("  dict: {}", dict.join(" "));
    println!("  order: {:?}", compiled.machine.order);
    for (k, v) in &compiled.stats {
        println!("  stat {} = {}", k, v);
    }
    Ok(())
}

// ---------------------------------------------------------------------- sim --

fn cmd_sim(a: SimArgs) -> Result<(), String> {
    let src = a.src.read()?;
    let mut opts = CompileOpts::default();
    a.src.apply(&mut opts);
    let compiled = compile_source(&src, &opts)?;
    debug_sim(&compiled, a.ticks);
    Ok(())
}

// --------------------------------------------------------------------- dump --

fn cmd_dump(a: DumpArgs) -> Result<(), String> {
    let src = a.src.read()?;
    let mut opts = CompileOpts::default();
    a.src.apply(&mut opts);
    let compiled = compile_source(&src, &opts)?;
    for (i, c) in compiled.machine.combs.iter().enumerate() {
        println!(
            "C{} rom={} out={:?} in(r={},g={}) conds={} rows={} else={}",
            i,
            c.rom,
            c.out,
            c.in_red,
            c.in_green,
            c.conds.len(),
            c.rows.len(),
            c.else_rows.len()
        );
    }
    for (i, b) in compiled.machine.bundles.iter().enumerate() {
        println!(
            "B{} e={} ops={:?} arms={:?}",
            i,
            b.e,
            b.ops
                .iter()
                .map(|o| format!("{:?}/{}", o.k, o.x))
                .collect::<Vec<_>>(),
            b.arms
                .iter()
                .map(|a| format!("{:?}->{}", a.g, a.t))
                .collect::<Vec<_>>()
        );
    }
    Ok(())
}

// ------------------------------------------------------------------ loading --

/// Run the compiler with an `indicatif` loading bar driven by the library's
/// terminal-free `Progress` reporter.
fn compile_with_bar(src: &str, opts: &CompileOpts, quiet: bool) -> Result<Compiled, String> {
    let prog = Progress::new();
    let mut opts = opts.clone();
    opts.progress = Some(prog.clone());
    let bar = new_bar(quiet);
    let (done, handle) = drive_bar(&prog, bar.clone());
    let result = compile_source(src, &opts);
    done.store(true, Ordering::Relaxed);
    let _ = handle.join();
    bar.finish_and_clear();
    result
}

fn new_bar(quiet: bool) -> ProgressBar {
    let bar = ProgressBar::new(0);
    bar.set_style(
        ProgressStyle::with_template(
            "{spinner:.green} {elapsed_precise} [{wide_bar:.cyan/blue}] {pos}/{len} ({eta}) {msg}",
        )
        .expect("static progress template is valid")
        .progress_chars("#>-"),
    );
    if quiet {
        bar.set_draw_target(ProgressDrawTarget::hidden());
    }
    bar
}

/// Mirror the library's `Progress` state onto the terminal bar, printing one
/// permanent line per finished compilation step.
fn drive_bar(prog: &Progress, bar: ProgressBar) -> (Arc<AtomicBool>, std::thread::JoinHandle<()>) {
    let done = Arc::new(AtomicBool::new(false));
    let stop = done.clone();
    let prog = prog.clone();
    let handle = std::thread::spawn(move || {
        let mut printed: Vec<bool> = vec![];
        loop {
            let stop_now = stop.load(Ordering::Relaxed);
            let steps = prog.steps();
            let total: usize = steps.iter().map(|s| s.total.max(1)).sum();
            let finished: usize = steps.iter().map(|s| s.done.min(s.total)).sum();
            bar.set_length(total.max(1) as u64);
            bar.set_position(finished as u64);
            let width = steps
                .iter()
                .map(|s| s.title.chars().count())
                .max()
                .unwrap_or(0);
            printed.resize(steps.len(), false);
            for (i, st) in steps.iter().enumerate() {
                let complete = matches!(st.phase, Phase::Done | Phase::Skipped);
                if complete && !printed[i] {
                    bar.println(format!(
                        " {} {:>2}/{}  {:<w$}  {}",
                        st.phase.mark(),
                        i + 1,
                        steps.len(),
                        st.title,
                        st.items(),
                        w = width
                    ));
                    printed[i] = true;
                }
            }
            match steps.iter().find(|s| matches!(s.phase, Phase::Running)) {
                Some(st) => bar.set_message(format!("{}  {}", st.title, st.items())),
                None => bar.set_message(prog.label()),
            }
            if stop_now {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    });
    (done, handle)
}

// ----------------------------------------------------------------- verbosity --

/// One-line description of what each compilation phase does, used by the
/// verbose report to introduce a group of steps.
fn phase_intro(pass: &str) -> (&'static str, &'static str) {
    match pass {
        "parse" => (
            "PHASE 1 - FRONTEND",
            "The compiler reads your source file and translates it into a low-level \
             counter-machine program: increment, decrement, add a constant, branch if \
             zero, jump, halt and tick-block rules.",
        ),
        "const_prop" | "const_regs" | "dce" | "peephole_dp" | "jump_thread" => (
            "PHASE 2 - OPTIMISATION",
            "The instruction stream is rewritten: constants are propagated, dead code \
             removed, jump targets threaded and repeated patterns folded - each rewrite \
             preserving the program's behaviour.",
        ),
        "bundle" => (
            "PHASE 3 - SCHEDULING",
            "The instruction stream is scheduled into one-tick bundles.",
        ),
        "single" | "rom_compress" | "lane_select" | "mode_select" | "wire_layout" => (
            "PHASE 4 - MACHINE CONSTRUCTION",
            "The bundles are lowered onto real combinators: ROM lookups compressed, \
             the retain mode selected, and wires laid out for the blueprint.",
        ),
        _ => ("OTHER STEPS", "Additional compilation steps."),
    }
}

/// Print a complete, narrative walk-through of the whole compilation pipeline.
fn print_verbose_report(compiled: &Compiled) {
    let events = &compiled.verbose_events;
    if events.is_empty() {
        eprintln!("\n=== VERBOSE (no per-pass events recorded) ===");
        return;
    }

    let total_ms: u128 = events.iter().map(|e| e.elapsed_ms).sum();
    let machine = &compiled.machine;
    let roms = machine.combs.iter().filter(|c| c.rom).count();
    let deciders = machine.combs.len().saturating_sub(roms);

    eprintln!();
    eprintln!(
        "╔════════════════════════════════════════════════════════════════════════════════════╗"
    );
    eprintln!(
        "║                    fci - VERBOSE COMPILATION REPORT                              ║"
    );
    eprintln!(
        "╚═══════════════════════════════════════════════════════════════════════════════════╝"
    );
    eprintln!();
    eprintln!("This report walks through, step by step, how your source program was turned");
    eprintln!("into a Factorio combinator blueprint.  Each phase is explained in plain");
    eprintln!("English, then illustrated with real numbers from this compilation.");
    eprintln!("Numbers marked with  ★  are the highlight figures - they showcase the depth");
    eprintln!("and amount of work the system performed.");
    eprintln!();
    eprintln!(
        "Final result: {} decider{}, {} bundle{}, {} signal{}",
        deciders,
        if deciders == 1 { "" } else { "s" },
        machine.bundles.len(),
        if machine.bundles.len() == 1 { "" } else { "s" },
        machine.dict.len(),
        if machine.dict.len() == 1 { "" } else { "s" }
    );
    eprintln!("Total compile time: {} ms", total_ms);
    eprintln!();

    let mut phase = "";
    for ev in events {
        let (title, intro) = phase_intro(&ev.pass);
        if title != phase {
            phase = title;
            eprintln!("══════════════════════════════════════════════════════════════════════════════════");
            eprintln!("{}", title);
            eprintln!("══════════════════════════════════════════════════════════════════════════════════");
            eprintln!();
            eprintln!("{}", intro);
            eprintln!();
        }
        eprintln!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
        eprintln!(
            "  {} - {}   (run {}, {} ms)",
            ev.pass,
            fcc::pass::PassManager::label(&ev.pass),
            ev.step + 1,
            ev.elapsed_ms
        );
        eprintln!();
        eprintln!("  What happened this time:");
        eprintln!("    {}", ev.detail);
        if !ev.metrics.is_empty() {
            eprintln!();
            eprintln!("  The numbers:");
            for m in &ev.metrics {
                let star = if m.highlight { " ★" } else { "" };
                eprintln!("      {:<26} {}{}", m.label, m.value, star);
            }
        }
        eprintln!();
    }

    eprintln!("══════════════════════════════════════════════════════════════════════════════════");
    eprintln!("HIGHLIGHT NUMBERS - the work the system performed, per step");
    eprintln!("══════════════════════════════════════════════════════════════════════════════════");
    eprintln!();
    eprintln!("These are the headline figures - the deepest, most significant work done at");
    eprintln!("each step.  Read them top to bottom to see the compilation story:");
    eprintln!();

    let mut shown: Vec<String> = Vec::new();
    let mut step_no: usize = 0;
    for ev in events {
        let highlights: Vec<&VerboseMetric> = ev.metrics.iter().filter(|m| m.highlight).collect();
        if highlights.is_empty() {
            continue;
        }
        step_no += 1;
        for h in &highlights {
            let key = format!("{}::{}", ev.pass, h.label);
            if shown.contains(&key) {
                continue;
            }
            shown.push(key);
            eprintln!(
                "  ★ [{:>2}] {}/{}  {} = {}",
                step_no,
                ev.step + 1,
                ev.pass,
                h.label,
                h.value
            );
        }
    }
    eprintln!();
    eprintln!("═════════════════════════════════════════════════════════════════════════════════");
    eprintln!("                         END OF VERBOSE REPORT");
    eprintln!("═════════════════════════════════════════════════════════════════════════════════");
    eprintln!();
}

// ------------------------------------------------------------------ simulator --

/// Run the interactive simulation for the given number of ticks.
fn debug_sim(compiled: &Compiled, ticks: usize) {
    use fcc::sim;
    use std::collections::HashMap;
    let pins: HashMap<String, i64> = compiled
        .machine
        .ports
        .ins
        .iter()
        .map(|(k, _)| (k.clone(), 0))
        .collect();
    let m = &compiled.machine;
    let mut fr = sim::fr_init(m, pins.clone(), ticks as u64);
    let mut st = sim::Wire::fresh(m);
    for t in 0..ticks {
        sim::step(m, &mut st, &pins);
        sim::fr_slice(&mut fr, m, (t + 1) as u64);
        let a: Vec<String> = m
            .order
            .iter()
            .map(|v| format!("{}={}", v, fr.var(v)))
            .collect();
        let b: Vec<String> = m
            .order
            .iter()
            .map(|v| format!("{}={}", v, st.var(m, v)))
            .collect();
        let same = m.order.iter().all(|v| fr.var(v) == st.var(m, v));
        let act = sim::active(m, &st);
        if !same || t < 12 || t + 3 >= ticks {
            println!(
                "t{}: pc={} fast[{}] net[{}] active{:?} {}",
                t,
                fr.pc,
                a.join(","),
                b.join(","),
                act,
                if same { "ok" } else { "DIVERGE" }
            );
        }
        if fr.pc < 0 {
            println!("HALTED at tick {}", t);
            break;
        }
    }
}

// --------------------------------------------------------------------- tests --

#[cfg(test)]
mod tests {
    use super::{extract_no_pass, Cli, Commands};
    use clap::Parser;

    fn argv(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn no_pass_only_swallows_registered_pass_names() {
        let (kept, passes) = extract_no_pass(argv(&[
            "fci",
            "compile",
            "a.c",
            "--no-pack",
            "--no-rom-runtime",
            "--no-dce",
            "--no-pass",
        ]));
        assert_eq!(kept[0], "fci");
        assert!(kept.contains(&"--no-pack".to_string()));
        assert!(kept.contains(&"--no-rom-runtime".to_string()));
        assert!(kept.contains(&"--no-pass".to_string()));
        assert_eq!(passes, vec!["dce".to_string()]);
    }

    #[test]
    fn compile_subcommand_parses() {
        let cli = Cli::try_parse_from(argv(&[
            "fci", "compile", "a.c", "--lang", "asm", "--lanes", "2",
        ]))
        .expect("compile command must parse");
        match cli.command {
            Commands::Compile(a) => {
                assert_eq!(a.src.file, "a.c");
                assert_eq!(a.src.lanes, 2);
            }
            _ => panic!("expected the compile subcommand"),
        }
    }
}
