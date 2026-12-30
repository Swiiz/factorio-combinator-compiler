// A lamp that blinks: half a second on, half a second off.
#out light signal-L small-lamp
int light;
int main(){
  while(1){
    light = 1; wait(30);
    light = 0; wait(30);
  }
}
