# Draw on lamps

A small colour screen.

```c
#screen scr 4 4 rgb
int main() {
  int i;
  for (i = 0; i < 4; i++) plot(scr, i, i, 255);
}
```

Colours are packed as red × 65536 + green × 256 + blue.
