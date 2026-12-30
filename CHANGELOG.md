# Changelog

## Unreleased

- A blueprint now holds only one constant combinator, decider combinators and
  the output devices. Arithmetic combinators and input deciders are gone.
- Inputs are a disabled section of the constant combinator.
- `#out var signal` without a device now really puts the value on that signal.
- `doom.c` and `doom_small.c` draw their pictures: the pictures are computed
  while compiling, one decider per frame. `doom.c` loops.
- Fixed: comparing an input with a variable was removed as dead code.
- Fixed: signals differing only in quality were treated as one.
- Fixed: RGB pixels could not be redrawn or cleared.
- Fixed: off-grid and overlapping entities and wires beyond reach.
- Wider cheat sheet, laid out as tables.

## 0.1.0

First release.

- Compiles a C subset or counter-machine assembly to a Factorio 2.1 blueprint.
- One decider combinator by default; `--multi` for the multi-combinator
  backend with lanes.
- `fci` command line: `compile`, `sim`, `bench`, `dump`.
- Online IDE with examples, lessons and a blueprint preview.
