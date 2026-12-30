# Blinker

Loops and waiting. 60 ticks = 1 second.

```c
#out light signal-L small-lamp
int light;
int main() {
  while (1) {
    light = 1; wait(30);
    light = 0; wait(30);
  }
}
```

`wait(n)` pauses for at least n steps of the machine.
