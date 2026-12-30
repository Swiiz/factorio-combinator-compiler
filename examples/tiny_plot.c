#screen scr 4 4 rgb 1116677
int main(){
  int i,y,c;
  for(i=0;i<4;i++){
    for(y=0;y<4;y++){
      c=1+y/4;
      plot(scr,i,y,c);
    }
  }
}