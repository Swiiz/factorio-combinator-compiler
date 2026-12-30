// stdlib: functions are inlined at each call site (no stack, no recursion)
int mul(int a,int b){int r=0,t=0;while(b){b--;while(a){a--;r++;t++;}if(b){b--;while(t){t--;r++;a++;}}}return r;}
int div(int a,int b){int q=0,r=0,c=0;while(b){b--;c++;}if(!c)return 0;while(a){while(a&&c){a--;r++;c--;}if(!c)q++;if(!a)return q;while(a&&r){a--;c++;r--;}if(!r)q++;if(!a)return q;}return q;}
int mod(int a,int b){int r=0,c=0;while(b){b--;c++;}if(!c)return 0;while(a){while(a&&c){a--;r++;c--;}if(!a){if(c)return r;return 0;}while(a&&r){a--;c++;r--;}if(!a){if(r)return c;return 0;}}return r;}
int min(int a,int b){if(a<b)return a;return b;}
int max(int a,int b){if(a>b)return a;return b;}
int absdiff(int a,int b){return (a-b)+(b-a);}
int pow(int a,int n){int r=1;while(n){n--;r*=a;}return r;}
int gcd(int a,int b){while(b){int t=a%b;a=b;b=t;}return a;}
int isqrt(int n){int r=0;while((r+1)*(r+1)<=n)r++;return r;}
int fact(int n){int r=1;while(n){r*=n;n--;}return r;}
int even(int n){return !(n%2);}
void wait(int n){while(n)n--;}
