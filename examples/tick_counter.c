// A clocked 2-bit counter: one synchronous tick block, one lamp per bit.
#out b0 signal-0 small-lamp
#out b1 signal-1 small-lamp
int b0, b1;
int main(){
  while(1){
    tick {
      // b0 toggles every tick; b1 toggles when b0 turns off
      if(b0){ b0 = 0; if(b1) b1 = 0; else b1 = 1; }
      else b0 = 1;
    }
  }
}