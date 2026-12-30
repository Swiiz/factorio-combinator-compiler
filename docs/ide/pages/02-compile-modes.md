# Compile modes

Single combinator by default, multi-combinator when you want speed.

## Single combinator
The default. One decider updates the variables and advances the program counter. A few more deciders are added only when needed: one per screen picture, and small ones for colour pixels and for outputs or compared variables that can go down. All constants and inputs share one constant combinator.

## Multi-combinator
The optimized option, chosen with **Compile mode** in Settings (or `--multi` on the command line).

- Uses fewer signals, so larger programs fit without quality signals.
- With 2 or more **Lanes**, independent instructions run in the same tick, so the program finishes sooner in game.
- Costs more combinators.

## Which one should I use?
Start with the default. Switch when the program must run faster, or needs too many signals.
