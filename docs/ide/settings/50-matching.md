---
id: matching
group: compiler
control: toggle
default: true
modes: multi
---
# Best-fit packing

Searches for the largest possible set of shared signals.

Uses maximum bipartite matching. Off uses a quicker greedy choice that may share fewer signals. Has no effect when Pack signals is off.
