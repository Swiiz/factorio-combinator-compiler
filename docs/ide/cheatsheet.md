#### Inputs and outputs
| Write this | What it does |
| --- | --- |
| `#in name signal-X` | Declares an input. Set it in the disabled section of the constant combinator. |
| `name` or `read(name)` | The input's current value. |
| `in(name)` | 1 if the input is above 0, otherwise 0. |
| `changed(name)` | How far the input moved since it was last read. |
| `#out var signal-Y` | Puts `var` on that signal of the red wire. |
| `#out var signal-Y small-lamp` | Adds a device that switches on while `var` is above 0. |

#### Program
| Write this | What it does |
| --- | --- |
| `int x = 5;` | A whole number, never below 0. |
| `if (a < b) { } else { }` | Branch. Combine tests with `&&`, `\|\|` and `!`. |
| `while (x) { }`, `for (i = 0; i < 8; i++) { }` | Loops; `break` and `continue` work. |
| `wait(n);` | Pauses while counting `n` down. |
| `halt();` | Stops the machine. |
| `#define NAME value` | Replaces a word before compiling. |
| `#include "file.h"` | Inserts another of your files (online IDE only). |

#### One game tick
| Write this | What it does |
| --- | --- |
| `tick { }` | Everything inside happens in one tick, using the values from its start. |
| `if (level < 50) pump = 1;` | Inside `tick`, a variable can be set to 0 or 1. |
| `wire go = a && b;` | Names a condition inside `tick`. |
| `at(flag, i)` | Picks variable `flag0`, `flag1` and so on inside `tick`. |

#### Screens and displays
| Write this | What it does |
| --- | --- |
| `#screen s 32 20 rgb` | Colour lamps; a colour is `0xRRGGBB` written as a decimal number. |
| `#screen s 32 20 rgb 1116677` | Colour lamps; each colour you plot is multiplied by the last number. |
| `plot(s, x, y, colour);` | Sets a pixel. Inside `tick`, colour and position must be known while compiling. |
| `#screen s 8 8 lamp pair` | On/off lamps that `tick` can change. |
| `pix(s, x, y) = 1;` | Sets a lamp of a `lamp pair` screen inside `tick`. |
| `#display d 3` | A 3 digit number display. |
| `show(d, value);` | Writes a number to it. |
