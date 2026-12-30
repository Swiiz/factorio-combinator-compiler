# Language reference

The C subset the compiler accepts.

## Values
Only `int`. Values are whole numbers and never negative: subtraction stops at zero. Division or modulo by zero gives zero.

## Statements
`if` / `else`, `while`, `do … while`, `for`, `break`, `continue`, `return`, `halt();`, `{ }` blocks and `tick { }`.

## Operators
`+ - * / %`, comparisons, `&& || !`, `=`, `+= -= *= /= %=`, `++`, `--`.

## Functions
Copied into each call site. No recursion. Calls with only constant arguments are often computed while compiling.

## Directives
| Directive | Meaning |
| --- | --- |
| `#define NAME value` | Replace a word with another |
| `#in name signal` | Input port |
| `#out var signal [entity]` | Output: on that wire signal, or driving a device |
| `#screen name W H [rgb] [lamp] [pair]` | Lamp matrix |
| `#display name digits` | Number display, written with `show_name(value)` |
| `#include "file"` | Insert another of your files (IDE only) |

## Assembly
Files ending in `.asm` are read as Factorio assembly. See `minimal_blinker.asm` for a small one.
