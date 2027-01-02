// Snake: ONE decider (+ its constant combinator), up to one tick per frame, real colours.
// Green body, blue head, red food, score bar on top:
// yellow = food eaten (ones, 0..11), blue = dozens, white = both. Game over shows a red frame
// and a white 5..1 countdown (5 s at 60 UPS, frozen while paused), then a new game starts.
// Board 12x12. Every cell is a set of one-bit flags, and the whole frame is one tick block.
#define W 12
#define H 12
#in up signal-U       // signal > 0 = pressed
#in down signal-D
#in left signal-L
#in right signal-R
#in speed signal-S    // frames per second: 0 = PAUSED, 1 .. 60 or more (1 tick per frame)

// lamp channels
#screen score 12 1 lamp pair
#screen dozen 12 1 lamp pair
#screen food  12 12 lamp pair
#screen body  12 12 lamp pair    // every snake cell except the head
#screen head  12 12 lamp pair
// hidden state
#screen tail  12 12 lamp pair
#screen vert  12 12 lamp pair    // direction to the next segment: 1 = up/down axis
#screen pos   12 12 lamp pair    //                               1 = down or right
#screen curx  12 1 lamp pair    // roaming food cursor (one-hot x and y)
#screen cury  12 1 lamp pair

#colorscreen score score dozen // red + green = yellow, blue = dozens
#colorscreen food body head    // red, green, blue

// one row of a 5x7 countdown digit, as a 5-bit mask
int font(int d,int r){
  if(d==1){ if(r==1) return 12; if(r==6) return 14; return 4; }
  if(d==2){ if(r==0) return 14; if(r==1) return 17; if(r==2) return 1; if(r==3) return 2;
            if(r==4) return 4; if(r==5) return 8; return 31; }
  if(d==3){ if(r==0||r==6) return 30; if(r==3) return 14; return 1; }
  if(d==4){ if(r==0) return 2; if(r==1) return 6; if(r==2) return 10; if(r==3) return 18;
            if(r==4) return 31; return 2; }
  if(r==0) return 31; if(r==1) return 16; if(r==2) return 30; if(r==5) return 17; if(r==6) return 14;
  return 1;
}
// 1 if board cell (x,y) is lit in digit d, drawn at columns 4..8, rows 3..9
int glyph(int d,int x,int y){
  if(x<4||x>8||y<3||y>9) return 0;
  int p=16;
  for(i=4;i<x;i++) p=p/2;
  return font(d,y-3)/p%2;
}
int main(){
  int started, dead, have, grow, eaten;
  int nu,nd,nl,nr;          // requested direction
  int cu,cd,cl,cr;          // direction of the last move
  int t0,t1,t2,t3,t4,t5;    // ticks since the last frame, binary
  int go;                   // 1 during a tick that plays a frame
  int booted;
  int d0,d1,d2,d3,d4,d5;    // ticks within the current second of the death screen
  int k1,k2,k3,k4;          // whole seconds elapsed on the death screen
  while(1){
    tick {
      // ---- frame timer (same scheme as pong.c) ----
      if(go){ t0 = 1; t1 = 0; t2 = 0; t3 = 0; t4 = 0; t5 = 0; }
      else if(in(speed)) {
        if(t0) t0 = 0; else t0 = 1;
        if(t0) { if(t1) t1 = 0; else t1 = 1; }
        if(t0 && t1) { if(t2) t2 = 0; else t2 = 1; }
        if(t0 && t1 && t2) { if(t3) t3 = 0; else t3 = 1; }
        if(t0 && t1 && t2 && t3) { if(t4) t4 = 0; else t4 = 1; }
        if(t0 && t1 && t2 && t3 && t4) { if(t5) t5 = 0; else t5 = 1; }
      }
      if(speed>=60) go = 1;
      else {
        if(go) go = 0;
        else for(n=1;n<60;n++){
          wire isN = (t0 && n%2 || !t0 && !(n%2)) && (t1 && n/2%2 || !t1 && !(n/2%2))
                  && (t2 && n/4%2 || !t2 && !(n/4%2)) && (t3 && n/8%2 || !t3 && !(n/8%2))
                  && (t4 && n/16%2 || !t4 && !(n/16%2)) && (t5 && n/32%2 || !t5 && !(n/32%2));
          if(isN && speed > 59/(n+1)) go = 1;
        }
      }

      // ---- food cursor: runs every tick, even while paused, visits every cell ----
      for(x=0;x<W;x++){
        if(pix(curx,(x+W-7)%W,0)) pix(curx,x,0) = 1; else pix(curx,x,0) = 0;
      }
      wire wrap = pix(curx,W-7,0) || pix(curx,W-6,0) || pix(curx,W-5,0) || pix(curx,W-4,0)
               || pix(curx,W-3,0) || pix(curx,W-2,0) || pix(curx,W-1,0);
      for(y=0;y<H;y++){
        if(wrap && pix(cury,(y+H-1)%H,0) || !wrap && pix(cury,y,0)) pix(cury,y,0) = 1;
        else pix(cury,y,0) = 0;
      }

      if(!booted){ booted = 1; pix(curx,0,0) = 1; pix(cury,0,0) = 1; }   // once only

      if(!started){
        // ---- new game: snake of length 3 in the middle, heading right ----
        started = 1; dead = 0; have = 0; grow = 0; eaten = 0;
        nu = 0; nd = 0; nl = 0; nr = 1;
        cu = 0; cd = 0; cl = 0; cr = 1;
        d0 = 0; d1 = 0; d2 = 0; d3 = 0; d4 = 0; d5 = 0;
        k1 = 0; k2 = 0; k3 = 0; k4 = 0;
        for(x=0;x<W;x++){
          pix(score,x,0) = 0; pix(dozen,x,0) = 0;
          for(y=0;y<H;y++){
            pix(food,x,y) = 0;
            if(y==H/2 && x==4) pix(head,x,y) = 1; else pix(head,x,y) = 0;
            if(y==H/2 && x>=2 && x<4) { pix(body,x,y) = 1; pix(pos,x,y) = 1; }
            else { pix(body,x,y) = 0; pix(pos,x,y) = 0; }
            if(y==H/2 && x==2) pix(tail,x,y) = 1; else pix(tail,x,y) = 0;
            pix(vert,x,y) = 0;
          }
        }
      } else {
        // ---- steering: latched every tick, a reversal is ignored ----
        wire upish = go && nu || !go && cu;
        wire dnish = go && nd || !go && cd;
        wire ltish = go && nl || !go && cl;
        wire rtish = go && nr || !go && cr;
        wire kU = in(up) && !dnish;
        wire kD = !kU && in(down) && !upish;
        wire kL = !kU && !kD && in(left) && !rtish;
        wire kR = !kU && !kD && !kL && in(right) && !ltish;
        wire any = kU || kD || kL || kR;
        if(any){
          if(kU) nu = 1; else nu = 0;
          if(kD) nd = 1; else nd = 0;
          if(kL) nl = 1; else nl = 0;
          if(kR) nr = 1; else nr = 0;
        }
        if(go){
          if(nu) cu = 1; else cu = 0;
          if(nd) cd = 1; else cd = 0;
          if(nl) cl = 1; else cl = 0;
          if(nr) cr = 1; else cr = 0;
        }

        wire step = go && !dead;
        wire shrink = step && !grow;
        wire newV = nu || nd;
        wire newP = nd || nr;

        // one-tick pulses / flags fed by the cells below
        if(eaten) { eaten = 0; have = 0; }
        if(go) grow = 0;

        for(x=0;x<W;x++){
          for(y=0;y<H;y++){
            // ---- the head leaves this cell ----
            wire here = step && pix(head,x,y) && !pix(body,x,y);
            wire inside = nu && y>0 || nd && y<H-1 || nl && x>0 || nr && x<W-1;
            wire outside = nu && y==0 || nd && y==H-1 || nl && x==0 || nr && x==W-1;
            if(step && pix(head,x,y) && outside) dead = 1;     // wall
            if(pix(head,x,y) && pix(body,x,y)) dead = 1;       // ran into itself
            wire mv = here && inside;
            if(mv){
              pix(head,x,y) = 0;
              pix(body,x,y) = 1;
              if(newV) pix(vert,x,y) = 1; else pix(vert,x,y) = 0;
              if(newP) pix(pos,x,y) = 1; else pix(pos,x,y) = 0;
              if(nu) pix(head,x,y-1) = 1;
              if(nd) pix(head,x,y+1) = 1;
              if(nl) pix(head,x-1,y) = 1;
              if(nr) pix(head,x+1,y) = 1;
            }
            // ---- the tail follows the stored directions ----
            if(shrink && pix(tail,x,y)){
              pix(tail,x,y) = 0;
              pix(body,x,y) = 0;
              if( pix(vert,x,y) && !pix(pos,x,y)) pix(tail,x,y-1) = 1;
              if( pix(vert,x,y) &&  pix(pos,x,y)) pix(tail,x,y+1) = 1;
              if(!pix(vert,x,y) && !pix(pos,x,y)) pix(tail,x-1,y) = 1;
              if(!pix(vert,x,y) &&  pix(pos,x,y)) pix(tail,x+1,y) = 1;
            }
            // ---- food ----
            if(!dead){
              if(pix(head,x,y) && pix(food,x,y)){ eaten = 1; grow = 1; }
              if(pix(head,x,y)) pix(food,x,y) = 0;
              if(!have && pix(curx,x,0) && pix(cury,y,0) && !pix(head,x,y) && !pix(body,x,y)){
                pix(food,x,y) = 1; have = 1;
              }
            } else {
              // death screen: white countdown digit inside a red frame
              wire digit = !k1 && glyph(5,x,y) || k1 && !k2 && glyph(4,x,y) || k2 && !k3 && glyph(3,x,y)
                        || k3 && !k4 && glyph(2,x,y) || k4 && glyph(1,x,y);
              wire frame = x==0 || x==W-1 || y==0 || y==H-1;
              if(digit || frame) pix(food,x,y) = 1; else pix(food,x,y) = 0;
              if(digit) pix(body,x,y) = 1; else pix(body,x,y) = 0;
              if(digit) pix(head,x,y) = 1; else pix(head,x,y) = 0;
            }
          }
        }

        // ---- score: base 12, up to 143 ----
        if(eaten){
          if(pix(score,10,0)){                    // 12th food: one more dozen
            for(x=0;x<W;x++) pix(score,x,0) = 0;
            pix(dozen,0,0) = 1;
            for(x=1;x<W;x++) if(pix(dozen,x-1,0)) pix(dozen,x,0) = 1;
          } else {
            pix(score,0,0) = 1;
            for(x=1;x<W;x++) if(pix(score,x-1,0)) pix(score,x,0) = 1;
          }
        }

        // ---- death screen timer: 5 x 60 ticks, then a new game ----
        if(dead && in(speed)){
          wire second = d0 && d1 && !d2 && d3 && d4 && d5;     // 59
          if(second){
            d0 = 0; d1 = 0; d2 = 0; d3 = 0; d4 = 0; d5 = 0;
            k1 = 1;
            if(k1) k2 = 1;
            if(k2) k3 = 1;
            if(k3) k4 = 1;
            if(k4) started = 0;
          } else {
            if(d0) d0 = 0; else d0 = 1;
            if(d0) { if(d1) d1 = 0; else d1 = 1; }
            if(d0 && d1) { if(d2) d2 = 0; else d2 = 1; }
            if(d0 && d1 && d2) { if(d3) d3 = 0; else d3 = 1; }
            if(d0 && d1 && d2 && d3) { if(d4) d4 = 0; else d4 = 1; }
            if(d0 && d1 && d2 && d3 && d4) { if(d5) d5 = 0; else d5 = 1; }
          }
        }
      }
    }
  }
}
