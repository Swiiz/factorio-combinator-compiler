# Factorio Combinator Compiler (FCC)

Compile C or Factorio assembly into Factorio 2.1 combinator blueprints — **in your browser or from your terminal**.

FCC turns a small subset of C (or counter-machine assembly) into a Factorio 2.1 combinator blueprint string. Paste that string into Factorio's blueprint import dialog and your program runs on combinators. The compiler's own exact simulator verifies every blueprint before it ships, so what compiles is what runs in-game.

**Try it now:** [swiiz.github.io/factorio-combinator-compiler](https://swiiz.github.io/factorio-combinator-compiler) — no install, no signup, compile directly in the browser.

<p align="center">
  <img src="https://img.shields.io/badge/version-0.1.0-blue.svg" alt="version">
  <img src="https://img.shields.io/badge/license-MIT-green.svg" alt="license">
  <img src="https://img.shields.io/badge/platform-web%7Ccli%7Crust-blue.svg" alt="platform">
</p>

## 1. Online IDE (GitHub Pages)

The fastest way to try FCC is the browser IDE. It compiles your source to a Factorio blueprint inside the tab — WebAssembly does the work, so nothing leaves your machine unless you choose to share it.

| Feature | What it does |
|---|---|
| **Source editor** | Write C or Factorio assembly with line numbers and syntax awareness |
| **Examples** | 14 built-in programs: counter, blinker, pong, sqr, rom_display, tiny_plot, traffic_light, fibonacci, gcd, chaser, doom, doom_small, minimal_blinker |
| **Compile** | One click turns source into a blueprint string |
| **Analysis** | Signal usage, machine layout, per-pass timing, combinator count, bundle count, signal count |
| **Blueprint visualizer** | SVG preview of deciders, lamps, and circuit wires |
| **Copy / download** | Copy the `0<base64(zlib(json))>` blueprint string directly into Factorio's import dialog |

### Try it live

1. Go to **https://swiiz.github.io/factorio-combinator-compiler**
2. Pick an example from the Explorer (or paste your own C/assembly)
3. Click **Compile**
4. Click **Copy blueprint string** and paste it into Factorio's blueprint import dialog

### Run the IDE locally

```sh
# Requires Rust and Python 3.8+
python build.py serve
# Open http://localhost:8000
```

On Windows use `py` instead of `python`; on macOS/Linux use `python3`.

---

## 2. Command-line interface (`fci`)

The same compiler is available as a standalone binary for automation, scripting, or offline use.

```sh
cargo build --workspace --release
./target/release/fci compile program.c
```

### CLI commands

| Command | What it does |
|---|---|
| `fci compile program.c` | Compile to a blueprint string (stdout) |
| `fci compile program.c -o base.txt` | Write blueprint to a file |
| `fci compile program.c --multi --lanes 4` | Multi-combinator backend with 4 lanes |
| `fci compile program.c --verbose` | Per-pass compilation report |
| `fci compile program.asm --lang asm` | Compile Factorio assembly |
| `fci compile program.c --qualities` | Widen signal pool 5× for larger programs |
| `fci sim program.c --ticks 60` | Tick-by-tick: fast interpreter vs exact network |
| `fci bench program.c` | Minimised-automaton benchmark |
| `fci dump program.c` | Print all combinators and bundles |

| CLI flag | Default | Meaning |
|---|---|---|
| `--lang c\|asm` | `c` | Source language |
| `--lanes N` | `1` | Instructions per tick (multi-combinator only) |
| `--mode fast\|safe` | `fast` | Retain mode (fast = merged, safe = separate) |
| `--no-pack` | off | Disable PC signal packing (multi only) |
| `--qualities` | off | Widen signal pool 5× |
| `--greedy-pack` | off | Greedy instead of maximum matching packing (multi only) |
| `--budget N` | `0` (unlimited) | Max signal count |
| `--single` | on | One decider for the whole machine |
| `--no-rom-runtime` | off | One decoder comb per ROM rule instead of batched |
| `--verbose` | off | Per-pass timing and stats |
| `--quiet` (`-q`) | off | Suppress loading bar |
| `--dump-asm` | off | Print generated assembly |
| `--no-pass <pass>` | off | Disable a specific optimisation pass (repeatable) |
| `-o, --out <file>` | stdout | Write blueprint to file |

Disable a pass: `--no-pass dce` (or `--no-dce` for short). See `fci compile --help` for the full list.

### Example output

```
compiled examples/counter.c: 2 deciders, 24 bundles, 25 signals (45 ms)
0eNrtXW1u20YQvUrA33QgfkiyDDRAvpzvpE2TNokRCJS0TohIpEpRTgLDB+g92ov1JN2VJS/ttbQ015Z3yIcAiUKLw/HsvMeZx...
```

---

## 3. Rust library (`fcc`)

The compiler core is a Rust library with no terminal or filesystem dependencies — it takes source text in and returns data out. It compiles to `wasm32-unknown-unknown`, which is what powers the online IDE.

```rust
use fcc::pipeline::{compile_source, CompileOpts};

let opts = CompileOpts::default();
let compiled = compile_source(source_text, &opts)?;
let blueprint = compiled.blueprint.encode(); // "0<base64(zlib(json))>"
```

| Crate | Kind | Role |
|---|---|---|
| [`fcc`](fcc) | library | Compiler core: frontend, optimiser, scheduler, machine builder, blueprint encoder. Wasm-compatible. |
| [`fcc-cli`](fcc-cli) | binary (`fci`) | Terminal interface: `clap` arguments + `indicatif` loading bar. |
| [`fcc-wasm`](fcc-wasm) | cdylib | Wasm bindings: `compile_wasm`, `fcc_examples`, `fcc_stdlib`, `fcc_version`. |

### Compile options

| Option | Default | Meaning |
|---|---|---|
| `lang` | `c` | `c` or `asm` |
| `lanes` | `1` | Instructions per tick (multi-combinator) |
| `mode` | `fast` | `fast` or `safe` retain mode |
| `pack` | `true` | Pack variable signals onto PC signals (multi only) |
| `qualities` | `false` | Widen signal pool 5× |
| `matching` | `true` | Optimal PC packing vs greedy |
| `budget` | `0` | Max signal count; `0` = unlimited |
| `single` | `true` | One decider for the whole machine |
| `rom_runtime` | `true` | Batched ROM decoders vs one per rule |
| `verbose` | `false` | Per-pass timing and stats |

If a program can't fit in one decider, the compiler automatically falls back to the multi-combinator backend (`stats["single.fallback"]` records why). If it still doesn't fit, quality variants are tried automatically.

### Passes

The pipeline runs pluggable passes over the assembly IR:

```
parse → const_prop → const_regs → dce → peephole_dp → jump_thread
      → bundle → single → rom_compress → lane_select → mode_select → wire_layout
```

The first six repeat until the program stops changing; the rest run once. Every pass except `parse` and `bundle` can be disabled via `--no-pass <name>`.

### Blueprints

`Blueprint::encode()` emits `0<base64(zlib(json))>` following the Factorio 2.1 combinator blueprint format: decider-combinators with `decider_conditions`/`outputs`/`else_outputs`, constant-combinators with `sections`, and small-lamps with `in_red`/`in_green` and `copy` rows.

### Verification

The compiler's own exact combinator-network simulator (`fcc::sim`) checks every compiled blueprint before it is returned. The test suite compiles all 15 examples in both backends and confirms the fast interpreter and exact network agree.

## Build and test

```sh
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets
```

### Build the online IDE locally

```sh
python build.py serve          # build and serve on http://localhost:8000
python build.py build          # build dist/ only
python build.py content        # refresh web text, examples and web files without Rust
python build.py check          # format, lint, test and build
```

Use `py` on Windows or `python3` on macOS/Linux if `python` is not found.

`web/style.css` is generated. After editing `web/app.css`, `web/tailwind.config.js` or class names in the web sources, regenerate it (needs Node) and commit it:

```sh
cd web
npm i --no-save tailwindcss@3 @tailwindcss/forms @tailwindcss/container-queries
npx tailwindcss -c tailwind.config.js -i app.css -o style.css
rm -rf node_modules
```

## License

MIT. See [`LICENSE`](LICENSE) for details.

---

<div align="center">
  <sub>Factorio Combinator Compiler v0.1.0 — first release. Blueprints are checked by the compiler's own simulator; report anything that behaves differently in the game.</sub>
</div>