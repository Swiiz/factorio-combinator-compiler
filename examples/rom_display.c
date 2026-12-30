// A ROM display: an 8x8 packed-RGB screen driven by plot() inside one tick
// block. While the view flag holds, the picture is one ROM decider whose
// constant output rows are the pixels.
#screen scr 8 8 rgb
#out v signal-V
int v;
int main(){
  v = 1;
  while(1){
    tick {
      if(v){
        plot(scr,0,0,16711680);   // red
        plot(scr,1,0,65280);      // green
        plot(scr,2,0,255);        // blue
        plot(scr,3,0,16776960);   // yellow
        plot(scr,4,0,16711935);   // magenta
        plot(scr,5,0,65535);      // cyan
        plot(scr,6,0,16777215);   // white
        plot(scr,7,0,8396816);    // brown
      }
    }
  }
}