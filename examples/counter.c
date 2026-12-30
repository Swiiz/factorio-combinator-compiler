#out count signal-C
#out done signal-D small-lamp
int count, done;
int main(){
  int i;
  for(i=0;i<10;i++){ count++; wait(3); }
  done = 1;
}
