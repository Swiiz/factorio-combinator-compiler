---
id: compiler
group: compiler
control: select
default: single
options: single=Single combinator; multi=Multi-combinator (optimized)
---
# Compile mode

**Single combinator** (default) puts the whole program in one decider. **Multi-combinator** is the optimized, faster option.

- **Single combinator:** one decider holds the variables and the program counter. It is the smallest footprint and the easiest to place. It needs two signals per instruction bundle, so large programs may need quality signals.
- **Multi-combinator:** splits the work over several deciders. It needs fewer signals, and with 2 or more lanes it runs several instructions in the same game tick.

If a program cannot be built as a single combinator, the IDE builds it in multi-combinator mode and says so above the output.
