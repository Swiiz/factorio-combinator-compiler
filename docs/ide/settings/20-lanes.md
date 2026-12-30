---
id: lanes
group: compiler
control: number
default: 1
min: 1
max: 16
modes: multi
---
# Lanes

How many instructions may run in the same tick.

With 1 lane the program runs one bundle per tick. 2 or 4 lanes can make it finish in fewer ticks, at the cost of extra combinators. The gain depends on how independent your instructions are.
