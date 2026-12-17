// Standalone C++20 packed CAS reference, not a production allocator.
#include <atomic>
#include <array>
#include <cstdint>
#include <cstdlib>
#include <iostream>
#include <thread>

static void require(bool ok) { if (!ok) std::abort(); }
struct Arena {
    static constexpr unsigned closing=4, reclaimed=8, count_mask=3;
    std::atomic<unsigned> word{0};
    bool pin() {
        auto old=word.load(std::memory_order_acquire);
        for (;;) {
            if (old>=closing || (old&count_mask)==2) return false;
            if (word.compare_exchange_weak(old,old+1,std::memory_order_acq_rel,std::memory_order_acquire)) return true;
        }
    }
    void release() {
        auto old=word.load(std::memory_order_acquire);
        for (;;) {
            require(old<reclaimed && (old&count_mask)>0);
            if (word.compare_exchange_weak(old,old-1,std::memory_order_acq_rel,std::memory_order_acquire)) return;
        }
    }
    bool close() {
        auto old=word.load(std::memory_order_acquire);
        for (;;) {
            if (old>=closing) return false;
            if (word.compare_exchange_weak(old,old|closing,std::memory_order_acq_rel,std::memory_order_acquire)) return true;
        }
    }
    bool reclaim() {
        unsigned expected=closing;
        return word.compare_exchange_strong(expected,reclaimed,std::memory_order_acq_rel,std::memory_order_acquire);
    }
};

int main() {
    { Arena a; require(a.pin()); require(a.pin()); require(!a.pin()); require(a.close());
      require(!a.close()); require(!a.pin()); require(!a.reclaim()); a.release();
      require(!a.reclaim()); a.release(); require(a.reclaim()); require(!a.reclaim()); require(!a.pin()); }
    constexpr unsigned trials=2000;
    unsigned successes=0, denied=0;
    for(unsigned trial=0;trial<trials;++trial) {
        Arena a;
        std::array<unsigned,2> payload{}, observed{};
        std::array<bool,2> accepted{};
        std::atomic<bool> start{false};
        auto wait=[&]{while(!start.load(std::memory_order_acquire)) std::this_thread::yield();};
        auto owner=[&](unsigned i){wait(); if((trial+i)%3==0) std::this_thread::yield();
            if(a.pin()){accepted[i]=true; payload[i]=trial+1; std::this_thread::yield(); a.release();}};
        std::thread p(owner,0),q(owner,1);
        std::thread closer([&]{wait(); if(trial%2==0) std::this_thread::yield(); require(a.close());});
        std::thread reclaimer([&]{wait(); while(!a.reclaim()) std::this_thread::yield(); observed=payload;});
        start.store(true,std::memory_order_release);
        p.join();q.join();closer.join();reclaimer.join();
        require(a.word.load(std::memory_order_acquire)==Arena::reclaimed);
        require(!a.pin() && !a.close() && !a.reclaim());
        for(unsigned i=0;i<2;++i){require(observed[i]==(accepted[i]?trial+1:0)); if(accepted[i])++successes;else ++denied;}
    }
    require(successes+denied==2*trials);
    std::cout<<"ARENA_NATIVE_CAS_PASS trials="<<trials<<" owner_attempts="<<2*trials<<" successful="<<successes<<" denied="<<denied<<" controls=11 REFERENCE_ONLY\n";
}
