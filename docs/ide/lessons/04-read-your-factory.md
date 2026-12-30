# Read your factory

Start a pump when a tank runs low.

```c
// Wire the tank to the "level" input port.
#in level signal-T
#out pump signal-P
int pump;
int main() {
  while (1) {
    tick {
      if (level < 5000) pump = 1;
      if (level > 20000) pump = 0;
    }
  }
}
```

Inside `tick { }` every condition is checked at once, in a single tick. Two thresholds stop the pump from flickering.
