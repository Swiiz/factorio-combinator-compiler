#screen scr 32 20 rgb 1116677
// The small companion to doom.c: a still picture of ceiling, floor and HUD.
// Use it to check that your screen works. The whole picture is one decider.
int color(int y){
  if(y>=16) return 15;            // HUD
  return 3+y/2;                   // gradient
}
int main(){
  int on;
  on=1;
  tick {
    if(on)
      for(i=0;i<32;i++)
        for(y=0;y<20;y++)
          plot(scr,i,y,color(y));
  }
}
