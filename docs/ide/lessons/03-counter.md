# Counter

Send a number on a signal.

```c
#out count signal-C
int count;
int main() {
  while (1) {
    count++;
    wait(60);
  }
}
```

Numbers are whole and never go below zero.
