# Source layout

## Rust Source Modules

### `fcc/src/lib.rs`
Library root. Declares all modules and the `visuals` feature gate.

### `fcc/src/pass.rs`
Pass manager infrastructure:
- `Pass` trait: name, tier, should_run, run
- `PassManager`: run_tier0, run_late_tiers, run_late_tiers_upto, plan_titles, plan_index, items_for, label
- `PassCtx`: compilation context (lanes, mode, pack, qualities, matching, budget, single, verbose, rom_runtime, progress, disabled, stats, etc.)
- `Progress`: loading bar reporter with callback support
- `VerboseEvent`, `VerboseMetric`: per-pass measurements

### `fcc/src/pipeline.rs`
- `compile_source()` retries with quality signals on "too many signals"
- `CompileOpts`: compilation options
- `Compiled`: compilation result (program, machine, asm, blueprint, stats, log, verbose_events)
- `compile_source()`: main entry point

### `fcc/src/codegen.rs`
Backend: bundles + signal assignment -> combinator network. Signal packing, lane structure, retain semantics, PC combinator, ROM decoders.

### `fcc/src/blueprint.rs`
Blueprint output: Factorio 2.1 JSON entity format and `0<base64(zlib(json))>` blueprint string encoding.

### `fcc/src/cfront.rs`
C frontend: parses C subset into assembly IR.

### `fcc/src/asm.rs`
Assembly parser: parses Factorio assembly into assembly IR.

### `fcc/src/ir.rs`
Core intermediate representations: Op, Program, Bundle, BOp, Arm, Comb, Row, Cond, Lit, Signal, Machine.

### `fcc/src/opt.rs`
Assembly optimizer: forward constant/zero dataflow, liveness, peephole dictionary.

### `fcc/src/sim.rs`
Exact combinator network simulator and minimizer.

### `fcc/src/single.rs`
Single-combinator backend: whole state machine in ONE decider.

### `fcc/src/bdd.rs`
Reduced ordered binary decision diagrams for ROM compression.

### `fcc/src/passes/`
`parse`, `const_prop`, `const_regs`, `dce`, `peephole` (`peephole_dp`),
`jump_thread`, `bundle`, `single`, `rom_compress`, `lane_select`,
`mode_select`, `wire_layout`. See [math.md](math.md).

### `fcc/src/bundle.rs`
Cuts the instruction stream into one-tick bundles.

### `fcc/src/pcpack.rs`
Maximum bipartite matching for PC-signal packing.

### `fcc/src/sigpool.rs`
Pool of Factorio signals.

### `fcc/src/miter.rs`, `sat.rs`, `bitvec.rs`
Bounded SAT equivalence check, used by the tests (`verify` feature).

### `fcc/src/asmfmt.rs`
Assembly formatter.

### `fcc/src/stdlib.c`
Standard library (inlined at each call site): mul, div, mod, min, max, absdiff, pow, gcd, isqrt, fact, even, wait.

## Wasm Bindings (`fcc-wasm/src/lib.rs`)

### Exports:
- `compile_wasm(source, opts, progress_cb) -> CompileResult`
- `fcc_version() -> string`
- `fcc_stdlib() -> string`

### Types:
- `CompileOptions`: lang, lanes, mode, pack, qualities, matching, budget, single, verbose, rom_runtime
- `CompileResult`: ok, error, asm, blueprint, stats, combinators, bundles, signals, verbose_events, blueprint_analysis, machine_analysis, pass_timeline
- `WasmVerboseMetric`: label, value, highlight
- `WasmVerboseEvent`: pass, step, detail, elapsed_ms, metrics

### Visuals module (`fcc::visuals`):
- `blueprint::analyze(value) -> BlueprintAnalysis`
- `machine::analyze(machine) -> MachineAnalysis`
- `pass_timeline::analyze(events) -> PassTimelineReport`

All derive `Serialize` for crossing wasm/JS boundary.

## Online IDE content

Examples live in `examples/`, IDE text in `docs/ide/`. `web_content.py` turns
both into `dist/content.json` at build time and fills the `{{key}}`
placeholders of `web/index.html`.

## Compile modes

`CompileOpts::single` defaults to `true`. The single backend enables quality
variants itself when needed; if it still cannot express the program, the
multi-combinator passes run and `stats["single.fallback"]` records why.
`CompileOpts::budget` is checked against the finished machine.

## Build

`python build.py` builds `dist/` and serves it. `python build.py check` runs
the content checks, formatting, clippy and tests. The slow Doom examples run
with `cargo test --release -p fcc --test examples -- --ignored`.
