// The first ten Fibonacci numbers on signal-F; lamp on signal-D when done.
#out a signal-F
#out done signal-D small-lamp
int a, done;
int main(){
  int b, t, i;
  b = 1;
  for(i=0;i<10;i++){ t = a + b; a = b; b = t; wait(10); }
  done = 1;
}
