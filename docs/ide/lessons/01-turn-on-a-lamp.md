# Turn on a lamp

Outputs are signals your factory can read.

```c
// #out <variable> <signal> [entity]
#out light signal-L small-lamp
int light;
int main() {
  light = 1;
}
```

`#out` connects a variable to a signal. Naming an entity places it in the blueprint too.
