# Alternate two lamps

Keep two outputs in step with one tick block.

```c
#out left signal-L small-lamp
#out right signal-R small-lamp
int left, right;
int main() {
  while (1) {
    tick {
      if (left) { left = 0; right = 1; }
      else { left = 1; right = 0; }
    }
  }
}
```

Both lamps change in the same tick.
