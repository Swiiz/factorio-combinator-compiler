// Start the pump below 5000 units, stop it above 20000.
// Wire the tank to the "level" input port.
#in level signal-T
#out pump signal-P
int pump;
int main(){
  while(1){
    tick {
      if(level < 5000) pump = 1;
      if(level > 20000) pump = 0;
    }
  }
}
