// Pong, 2 combinators, up to ONE TICK PER FRAME (set by the speed input).
// The whole frame is one tick { } block: paddles, AI, ball, bounce, score, serve and all pixel changes are
// evaluated in parallel by the same decider. The second combinator is the program counter.
#screen scr 12 9 lamp pair   // row 0 = score bar, rows 1-8 = court; "pair": pixel = p - q, lit while p > q
#in up signal-U              // wire a button / circuit: signal > 0 = pressed
#in down signal-D
#in speed signal-S            // frames per second: 0 or not wired = PAUSED, 1 (slow) .. 60 or more (1 tick per frame)
// You: left paddle. AI: right paddle (moves every other frame, so it can be beaten).
// Score bar: your points light up from the left, the AI's from the right. First to 6 wins, then it restarts.
//
// The lamps ARE the game state where possible: paddle position = lit pixels of columns 0 and 11,
// ball column = the lit court pixel, score = lit pixels of row 0. In court coordinates y = 0..7,
// court pixel (x,y) is pix(scr,x,y+1).
int main(){
  int row0,row1,row2,row3,row4,row5,row6,row7;  // one-hot ball row (also kept while the ball is on a paddle column)
  int dx,dy;            // dx 1 = right, dy 1 = down
  int outL,outR;        // the ball is on the left / right paddle column (hidden)
  int slow,started;
  int t0,t1,t2,t3,t4,t5;  // ticks since the last frame, in binary
  int go;                 // 1 during the tick that plays a frame
  while(1){
    tick {
      // ---- frame timer: a frame is due once speed * ticks >= 60; a new speed applies at once ----
      // count the ticks since the last frame (binary ripple counter, restarted by every frame;
      // frozen while the speed is 0, so the game resumes exactly where it was paused)
      if(go){ t0 = 1; t1 = 0; t2 = 0; t3 = 0; t4 = 0; t5 = 0; }
      else if(in(speed)) {
        if(t0) t0 = 0; else t0 = 1;
        if(t0) { if(t1) t1 = 0; else t1 = 1; }
        if(t0 && t1) { if(t2) t2 = 0; else t2 = 1; }
        if(t0 && t1 && t2) { if(t3) t3 = 0; else t3 = 1; }
        if(t0 && t1 && t2 && t3) { if(t4) t4 = 0; else t4 = 1; }
        if(t0 && t1 && t2 && t3 && t4) { if(t5) t5 = 0; else t5 = 1; }
      }
      // go = the next tick plays a frame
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
      if(!started){
        // ---- first frame: ball at (6,3) going right/down, both paddles at rows 2..4 ----
        started = 1; dx = 1; dy = 1; row3 = 1; pix(scr,6,4) = 1;
        for(y=3;y<=5;y++){ pix(scr,0,y) = 1; pix(scr,11,y) = 1; }
      } else if(go){
        wire out = outL || outR;
        // ---- your paddle ----
        wire mvUp = in(up) && !pix(scr,0,1);
        wire mvDn = !mvUp && in(down) && !pix(scr,0,8);
        for(y=1;y<=8;y++){
          if(y<8 && mvUp && pix(scr,0,y+1) && !pix(scr,0,y)) pix(scr,0,y) = 1;
          if(mvUp && pix(scr,0,y) && !(y<8 && pix(scr,0,y+1))) pix(scr,0,y) = 0;
          if(y>1 && mvDn && pix(scr,0,y-1) && !pix(scr,0,y)) pix(scr,0,y) = 1;
          if(mvDn && pix(scr,0,y) && !(y>1 && pix(scr,0,y-1))) pix(scr,0,y) = 0;
        }
        // ---- AI paddle: chase the ball, every other frame ----
        wire act = !slow;
        if(slow) slow = 0; else slow = 1;
        // k = top court row of the AI paddle (0..5), r = ball row
        for(k=0;k<6;k++){
          wire top = pix(scr,11,k+1) && !(k>0 && pix(scr,11,k));
          for(r=0;r<8;r++){
            if(act && top && at(row,r) && k>0 && r<=k){        // move up
              pix(scr,11,k) = 1; pix(scr,11,k+3) = 0;
            }
            if(act && top && at(row,r) && k<5 && r>=k+2){      // move down
              pix(scr,11,k+4) = 1; pix(scr,11,k+1) = 0;
            }
          }
        }
        // ---- ball ----
        for(r=0;r<8;r++){
          wire goDown = r==0 || (r<7 && dy);
          // does the paddle (after its move in this frame) cover the ball row r?
          wire hitL = 0; wire missL = 0; wire hitR = 0; wire missR = 0;
          for(k=0;k<6;k++){
            wire topL = pix(scr,0,k+1) && !(k>0 && pix(scr,0,k));
            wire U = k>0 && in(up);
            wire D = !U && k<5 && in(down);
            wire N = !U && !D;
            hitL = hitL || topL && (U && r>=k-1 && r<=k+1 || D && r>=k+1 && r<=k+3 || N && r>=k && r<=k+2);
            missL = missL || topL && (U && !(r>=k-1 && r<=k+1) || D && !(r>=k+1 && r<=k+3) || N && !(r>=k && r<=k+2));
            wire topR = pix(scr,11,k+1) && !(k>0 && pix(scr,11,k));
            wire aiU = k>0 && r<=k;       // where the AI goes on an active frame
            wire aiD = k<5 && r>=k+2;
            wire moved = aiU && r>=k-1 || aiD && r<=k+3 || !aiU && !aiD && r>=k && r<=k+2;
            wire kept = r>=k && r<=k+2;
            hitR = hitR || topR && (act && moved || !act && kept);
            missR = missR || topR && (act && !moved || !act && !kept);
          }
          // row flags and vertical direction (the row is tracked even while the ball is hidden)
          if(!out && at(row,r)){
            at(row,r) = 0;
            if(goDown && r<7) at(row,r+1) = 1;
            if(!goDown && r>0) at(row,r-1) = 1;
            if(r==0) dy = 1;
            if(r==7) dy = 0;
          }
          // columns: every source pixel x moves to x+1 or x-1. A lit court pixel is itself the proof
          // that the ball is visible and in row r, so no other state needs testing here.
          for(x=1;x<=10;x++){
            if(pix(scr,x,r+1)){
              pix(scr,x,r+1) = 0;
              wire right = x==1 && !dx && hitL || dx && !(x==10) || dx && x==10 && missR;
              wire left = x==1 && !dx && missL || !dx && !(x==1) || dx && x==10 && hitR;
              if(x==1 && !dx && hitL) dx = 1;
              if(x==10 && dx && hitR) dx = 0;
              for(ny=r-1;ny<=r+1;ny++){
                wire v = goDown && ny==r+1 || !goDown && ny==r-1;
                if(v){
                  if(right && x<10) pix(scr,x+1,ny+1) = 1;
                  if(left && x>1) pix(scr,x-1,ny+1) = 1;
                }
              }
              if(x==10 && right) outR = 1;
              if(x==1 && left) outL = 1;
            }
          }
        }
        // ---- serve: ball was on a paddle column ----
        if(out){
          outL = 0; outR = 0;
          pix(scr,6,4) = 1; row3 = 1;
          for(r=0;r<8;r++) if(r!=3) at(row,r) = 0;
          if(dx) dx = 0; else dx = 1;
          if(dy) dy = 0; else dy = 1;
        }
        // ---- score bar ----
        // AI point (ball left your side): light the next pixel from the right; 6th point clears the bar
        for(i=0;i<5;i++)
          if(outL && !pix(scr,7,0) && !pix(scr,11-i,0) && (i==0 || pix(scr,12-i,0))) pix(scr,11-i,0) = 1;
        // your point: next pixel from the left
        for(i=0;i<5;i++)
          if(outR && !pix(scr,4,0) && !pix(scr,i,0) && (i==0 || pix(scr,i-1,0))) pix(scr,i,0) = 1;
        if(outL && pix(scr,7,0) || outR && pix(scr,4,0))
          for(x=0;x<12;x++) pix(scr,x,0) = 0;
      }
    }
  }
}
