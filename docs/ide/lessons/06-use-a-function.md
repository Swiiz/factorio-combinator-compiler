# Write a function

Functions are copied into each place that calls them.

```c
#out total signal-T
int total;
int square(int n) { return n * n; }
int main() {
  int i;
  for (i = 1; i <= 4; i++) total += square(i);
}
```

There is no call stack, so a function cannot call itself.
