#screen scr 32 20 rgb 1116677
// Doom-like raycaster: side-shaded walls, sprite, HUD, distance fog.
// 32 rays, perpendicular distance (no fisheye). The player walks forward
// through a multi-room level over 12 frames, then the walk starts again.
// N/S walls are brighter than E/W walls for depth perception.
// Distant walls are dimmed by fog.
//
// The compiler casts every ray while it builds the blueprint, so the game only
// has to show the pictures: one decider per frame holds its 640 pixel values,
// and the main decider picks the frame. A new frame appears every 16 ticks.
int wall(int x,int y){
  if(x==0||y==0||x==15||y==9) return 1;           // outer boundary
  if(x==4&&y==4) return 1;                         // pillar
  if(x==7&&(y==2||y==6)) return 1;                 // twin columns
  if(x==10&&(y<4||y>4)) return 1;                  // inner wall w/ doorway
  if(x==12&&y==6) return 1;                        // alcove block
  if(x==2&&y==7) return 1;                         // side room wall
  return 0;
}
// colour of the pixel in column i, row y of frame f
int color(int f,int i,int y){
  int mg,neg,cx,cy,xf,yf,n,hit,side,hh,dy,c;
  int sx=12,sy=5;                                  // sprite at tile (12,5)
  if(y>=14&&y<16&&(i==13||i==14||i==17||i==18)) return 9;   // gun body
  if(y>=12&&y<16&&(i==15||i==16)) return 13;                // gun barrel
  if(y>=7&&y<=8&&(i==15||i==16)) return 15;                 // crosshair
  if(y>=18&&i<24) return 10;                                // HUD: health bar
  if(y>=16) return 2;
  mg=absdiff(i,16)/4; neg=i<16;
  cx=1+f/2; xf=(f%2)*8; cy=4; yf=8; n=0; hit=0; side=0;
  while(!hit){
    n++; side=0;
    xf+=4; if(xf>=16){ xf-=16; cx++; }
    yf+=mg; if(yf>=16){ yf-=16; side=1; if(neg) cy--; else cy++; }
    hit=wall(cx,cy);
  }
  hh=1+14/n;
  dy=absdiff(2*y+1,16);
  if(dy<2*hh){
    int fog=0; if(n>8) fog=(n-8)/2;
    int base=14; if(side) base=11;
    c=base-n/2-fog; if(c<2) c=2;
    if(cx==sx&&cy==sy&&n<10) c=13;                 // sprite
    return c;
  }
  if(y<8) return 1+y/4;                            // ceiling
  return 2+(y-8)/3;                                // floor
}
int main(){
  int fr0,fr1,fr2,fr3,fr4,fr5,fr6,fr7,fr8,fr9,fr10,fr11;  // one-hot frame
  int t0,t1,t2,t3;                                 // ticks within a frame
  fr0=1;
  while(1){
    tick {
      if(t0) t0=0; else t0=1;
      if(t0) { if(t1) t1=0; else t1=1; }
      if(t0&&t1) { if(t2) t2=0; else t2=1; }
      if(t0&&t1&&t2) { if(t3) t3=0; else t3=1; }
      wire next = t0&&t1&&t2&&t3;
      for(f=0;f<12;f++){
        if(at(fr,f)){
          if(next){
            at(fr,f)=0;
            if(f<11) at(fr,f+1)=1;
            if(f==11) fr0=1;
          }
          for(i=0;i<32;i++)
            for(y=0;y<20;y++)
              plot(scr,i,y,color(f,i,y));
        }
      }
    }
  }
}
