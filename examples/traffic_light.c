// Traffic light: green, yellow, red, repeating.
#out red signal-R small-lamp
#out yellow signal-Y small-lamp
#out green signal-G small-lamp
int red, yellow, green;
int main(){
  while(1){
    green = 1; wait(120); green = 0;
    yellow = 1; wait(40); yellow = 0;
    red = 1; wait(120); red = 0;
  }
}
