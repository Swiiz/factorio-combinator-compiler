---
id: mode
group: compiler
control: select
default: fast
options: fast=Fast; safe=Safe
modes: multi
---
# Retain mode

How variables keep their value from one tick to the next.

- **Fast:** merges the keep-value logic into the first decider. The compiler simulates it first and switches to Safe by itself if the results differ.
- **Safe:** always uses a separate decider to keep values. One more combinator, most conservative behavior.
