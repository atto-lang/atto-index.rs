#include <cstdint>
#include <limits>
#include <cstdio>
#include <cstdlib>
#include <bit>
#include <initializer_list>
using I=std::int64_t; using U=std::uint64_t;
constexpr I mn=std::numeric_limits<I>::min();
constexpr I mx=std::numeric_limits<I>::max();
struct Outcome{I value; unsigned status;};
struct QR{U q,r;};
U magnitude(I x){U u=static_cast<U>(x);return x<0?U{0}-u:u;}
QR divide_magnitude(U a,U b){U q=0,r=0;for(unsigned i=64;i>0;--i){r=(r<<1)|((a>>(i-1))&1);q<<=1;if(r>=b){r-=b;q|=1;}}return {q,r};}
I restore(U m,bool neg){if(m>static_cast<U>(mx)+(neg?1:0))std::abort();if(neg&&m==U{1}<<63)return mn;return neg?-static_cast<I>(m):static_cast<I>(m);}
Outcome checked(I a,I b,bool remainder){if(!b)return {0,2};if(!remainder&&a==mn&&b==-1)return {0,1};auto qr=divide_magnitude(magnitude(a),magnitude(b));return {remainder?restore(qr.r,a<0):restore(qr.q,(a<0)!=(b<0)),0};}
void check(I a,I b){for(bool rem:{false,true}){auto out=checked(a,b,rem);unsigned status=b==0?2:!rem&&a==mn&&b==-1?1:0;I expected=status?0:rem?(b==-1?0:a%b):a/b;if(out.value!=expected||out.status!=status)std::abort();}if(b){auto a0=magnitude(a),b0=magnitude(b);auto qr=divide_magnitude(a0,b0);if(qr.r>=b0||static_cast<__uint128_t>(b0)*qr.q+qr.r!=a0)std::abort();}}
U state=0x1f2e3d4c5b6a7988ULL; U next(){state^=state<<13;state^=state>>7;state^=state<<17;return state;}
void structured() {
    unsigned long long pairs=0;
    // Exact multiples and adjacent values for every signed power-of-two
    // divisor, both signs, and both signed dividend extremes.
    using W=__int128_t;
    const W lo=mn, hi=mx;
    for (unsigned k=0;k<64;++k) {
        W power=W{1}<<k;
        for (int sign:{-1,1}) for (int db:{-1,0,1}) {
            W b=sign*power+db;
            if (b<lo || b>hi || !b) continue;
            W qa=lo/b, qb=hi/b;
            for (W q:{qa,qb,W{-2},W{-1},W{0},W{1},W{2}}) {
                for (int delta:{-2,-1,0,1,2}) {
                    W a=q*b+delta;
                    if (a<lo || a>hi) continue;
                    check(static_cast<I>(a),static_cast<I>(b));
                    ++pairs;
                }
            }
        }
    }
    if (!pairs) std::abort();
    std::printf("DIVREF_STRUCTURED_PASS pairs=%llu signed_operations=%llu\n",pairs,2*pairs);
}

int main(){structured();unsigned n=0;for(int a=-128;a<128;++a)for(int b=-128;b<128;++b){check(a,b);++n;}unsigned e=0;I vals[]={mn,mn+1,-2,-1,0,1,2,mx-1,mx};for(auto a:vals)for(auto b:vals){check(a,b);++e;}for(unsigned k=0;k<200000;++k){auto a=std::bit_cast<I>(next());auto b=std::bit_cast<I>(next());check(a,b);}std::printf("DIVREF_PASS exhaustive8=%u boundary=%u random=200000 signed_operations=%u\n",n,e,2*(n+e+200000));}
