// Greatest common divisor by repeated subtraction.
#out a signal-G
int a;
int main(){
  int b;
  a = 48; b = 18;
  while(a != b){
    if(a > b) a -= b; else b -= a;
  }
}
