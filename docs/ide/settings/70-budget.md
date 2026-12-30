---
id: budget
group: compiler
control: number
default: 0
min: 0
---
# Signal budget

Stops the build if it needs more signals than this. 0 means no limit.

Useful when the machine shares a circuit network with other things and you want to keep signals free.
