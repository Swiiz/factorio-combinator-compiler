// A light that runs across four lamps.
#out l0 signal-0 small-lamp
#out l1 signal-1 small-lamp
#out l2 signal-2 small-lamp
#out l3 signal-3 small-lamp
int l0, l1, l2, l3;
int main(){
  l0 = 1;
  while(1){
    wait(10);
    tick {
      if(l0) { l0 = 0; l1 = 1; }
      if(l1) { l1 = 0; l2 = 1; }
      if(l2) { l2 = 0; l3 = 1; }
      if(l3) { l3 = 0; l0 = 1; }
    }
  }
}
