# How the compiler works

The passes, in order:

```
parse → const_prop → const_regs → dce → peephole_dp → jump_thread
      → bundle → single → rom_compress → lane_select → mode_select → wire_layout
```

The first six (up to `jump_thread`) repeat until the program stops changing;
the rest run once. `single` is the default backend. `lane_select` and
`mode_select` only act for the multi-combinator backend (`--multi`). Every
pass except `parse` and `bundle` can be switched off with `--no-pass <name>`.

---

## 0. Single-combinator backend

`src/single.rs` compiles the **whole state machine into one decider**
(the default), which is the minimal combinator count for any program.

The classic machine needs one decider per lane plus a `next` decider that
advances the program counter, because a decider can only write one wire colour.
The single backend removes the second decider by moving the program counter
onto the **red data wire** as a p/q pair:

```text
active(k)  ⟺  PCp[k] > PCq[k]     (both on the red wire)
```

so the same decider that updates the variables can also advance the PC. The
observations that make one output list sufficient:

* every update is `+1` on exactly one half of a p/q pair:
  `inc` → `PCp`/`PX` +1, `dec` → `QX` +1 (guarded by `PX > QX`, so it
  saturates at zero like the reference), `set`/`clr` → `+1` on the half that
  changes the sign;
* the one-lane bundler maintains the invariant that each bundle performs at
  most one update per signal per tick (a second `inc` of the same variable
  cuts the bundle), so one uniform `{each, +1}` row is enough;
* the retain is the decider's `else` branch (`{each, copy}` from red), so every
  signal not selected by a rule is carried to the next tick unchanged.

The PC is maintained additively: a set rule `pc(k) ∧ g ∧ sel(PCp[t])` and a
clear rule `pc(k) ∧ sel(PCq[k])`. Two details make this exact:

* **Self-arms.** An arm whose target is the current bundle would need the clear
  suppressed, and once the guard holds the clear would never fire again. The
  pass therefore redirects every self-arm to a fresh empty *trampoline* bundle
  that arms straight back, so no bundle targets itself, the clear is
  unconditional, and a bundle is active for at most one tick.
* **Arm priority.** The fast interpreter takes the FIRST matching arm, while a
  decider fires every matching group. Each arm's group therefore also requires
  that no earlier arm matched: `pc(k) ∧ g_i ∧ ¬g_0 ∧ … ∧ ¬g_{i-1}`. `¬g` is a
  disjunction of the negated atoms (one OR-group each, cross product for
  several negated arms). Arms that are provably exclusive (a literal appears
  positively in one guard and negatively in the other) skip the negation, and
  an unconditional earlier arm makes all later arms unreachable.

Bootstrap: one signal `B` on the red wire starts at 0; the two groups
`B = 0 ∧ sel(B)` and `B = 0 ∧ sel(PCp[0])` latch `B` to 1 and start bundle 0,
and never fire again afterwards (the network lags the interpreter by exactly
this one bootstrap tick).

PC packing is disabled in this backend: the PC halves are always live and the
`each == id` selector gating a PC-set group is identical to the one gating the
variable's op group, so a variable sharing a PC signal would be
indistinguishable from the program counter.

A ROM picture decoder is still a separate decider (a constant look-up table,
not computation), so a program with ROM entries compiles to one machine decider
plus one decoder per distinct ROM guard.

`--lanes N` (the multi-decider backend) remains available for throughput: one
bundle per tick versus several lanes executing independent operations of the
same bundle in parallel.

---

## 1. Instruction-stream rewrites

* `const_prop`, `dce`, `jump_thread`: forward constant/zero dataflow and
  liveness (`src/opt.rs`) drive branch folding, removal of dead work and jump
  threading.
* `const_regs`: a register that is only set up in the prologue and then only
  compared against an input port is baked into the constant combinator. Other
  compared variables, outputs and colour pixels that can go down are kept in one
  signal and updated by deciders that output a positive or negative constant.
* `peephole_dp`: `dp[i] = min over patterns P at i of cost(P) + dp[i + len(P)]`
  over a small dictionary (increment runs, inc/dec cancellation, merged adds,
  jumps to the next instruction).

## 2. Bundling

`src/bundle.rs` walks the instruction stream and cuts one-tick bundles at loop
heads, conflicting inc/dec pairs, arm and row limits, tick blocks and lane
overflow.

## 3. PC-signal packing

In the multi-combinator backend a variable half can reuse the PC signal of any
bundle that never touches it. The assignment is a maximum bipartite matching
(Kuhn's augmenting paths, `src/pcpack.rs`), turned off with `--no-pack`.

## 4. ROM compression

For large ROMs, rows naming the same signal are summed and the guard is rebuilt
from a reduced ordered BDD (`src/bdd.rs`). A rewrite is kept only if it shrinks
the combinator.

## 5. Retain mode

`mode_select` simulates the merged ("fast") and separate ("safe") retain forms
of the multi-combinator machine against the interpreter and picks `safe` when
they diverge.

## 6. Wire layout

Combinators are placed and chained on the data wire; lamps are wired in snake
order so every wire joins neighbours.

## 7. Equivalence check (tests only)

`src/miter.rs` builds a bounded SAT miter of two machines (`varisat`). It is the
test suite's oracle and is only compiled with the `verify` feature.

---

## Signal model

* Red wire = data: variable values as p/q pairs, one signal per half.
* Green wire = control: the program counter and input pins.
* Decider conditions select on the program counter via an `each` signal, so
  the PC signal for bundle `k` has runtime value `2k+2` / `2k+3`
  (false / true arms).
* A variable reuses the PC signal of any bundle that never touches it; its
  select id becomes `2k+2`, which cuts one signal per variable down to zero
  while there are enough bundles.

## Blueprint encoding

`Blueprint::encode()` emits `0<base64(zlib(json))>`. The JSON entity format
follows Factorio 2.1: decider-combinator with `decider_conditions` and
`outputs` (plus `else_outputs`), constant-combinator with `sections`, and
small-lamp with `circuit_enabled: false`, `use_colors: true` and
`color_mode: 1/2` per mode. Implementation: `src/blueprint.rs`.

## Simulator

`sim.rs` implements the fast interpreter (`fr_slice`, the same semantics as
the backend), the exact combinator-network evaluator (`eval_c`/`step`), the
naive one-instruction-per-step interpreter (`interpret`) used as the
reference semantics, and `minimize()` returning the reduced automaton.
