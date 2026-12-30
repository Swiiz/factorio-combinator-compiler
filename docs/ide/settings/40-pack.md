---
id: pack
group: compiler
control: toggle
default: true
modes: multi
---
# Pack signals

Lets variables reuse program-counter signals.

A variable can share a signal with an instruction bundle that never touches it. This lowers the number of signals used. Turn it off to make the signals easier to read while debugging.
