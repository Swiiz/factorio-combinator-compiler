# Tick blocks

Do a lot of work in exactly one game tick.

Every condition inside `tick { }` reads the values from the start of the tick, and every assignment happens at its end.

## Allowed inside
- `if` / `else` and nested blocks
- `for` loops, unrolled while compiling
- `wire name = condition;` to name a condition
- setting a flag to 0 or 1
- `at(base, i)` to pick a numbered flag
- `pix(screen, x, y)` on a screen declared `lamp pair`
- `plot(...)` on an `rgb` screen

## Example
```c
#out b0 signal-0 small-lamp
#out b1 signal-1 small-lamp
int b0, b1;
int main() {
  while (1) {
    tick {
      if (b0) { b0 = 0; if (b1) b1 = 0; else b1 = 1; }
      else b0 = 1;
    }
  }
}
```
