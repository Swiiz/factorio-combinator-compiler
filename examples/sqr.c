// Integer square root: result = floor(sqrt(x))
// Newton's method: y = (y + x/y) / 2, converges in ~10 ticks.
// Each iteration takes 1 tick (wait(1)); total latency ~10 ticks.
#out result signal-result
int x, result, y, step;

int main() {
    while (1) {
        if (x > 1) {
            step = 0;
            y = x;                    // initial guess
            while (step < 10) {
                y = (y + x / y) / 2;  // Newton iteration
                step = step + 1;
                wait(1);              // one tick per iteration
            }
            // Integer-division correction for off-by-one:
            // x / y < y  <=>  y*y > x  (floor sqrt)
            if (x / y < y) result = y - 1;
            else result = y;
        } else {
            result = x;               // sqrt(0)=0, sqrt(1)=1
        }
        wait(1);
    }
}
